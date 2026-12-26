//! Works out who the names in a book are: which of them are people, and which
//! are the same person.
//!
//! Two names are taken for one person only when nothing speaks against it. The
//! test that settles most families is whether the two are ever named in one
//! sentence: a book that says "Mr. Osborne" and "George" together a dozen
//! times has two men in it. A name that could be several people is left out,
//! because a list with somebody missing is a smaller fault than a list that
//! says one person is another.

use super::scan::{sign, title, Mention, Scan};

use super::words::{kind, Title, OWN_PET, PET, REIGNS, TITLES};
use std::collections::HashMap;

/// All the places one way of naming somebody is used.
#[derive(Clone, Debug, Default)]
pub struct Form {
    pub title: Option<u8>,
    pub units: Vec<u32>,
    pub mentions: Vec<u32>,
    sentences: Vec<u32>,
    evidence: Evidence,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Evidence {
    /// Spoke, acted, owned a face or a voice.
    person: usize,
    /// Kin beside the name, spoken to, "who" after it.
    likely: usize,
    place: usize,
    thing: usize,
    towards: usize,
    he: usize,
    she: usize,
    first: usize,
}

impl Evidence {
    fn add(&mut self, signs: u16) {
        let has = |sign: u16| usize::from(signs & sign != 0);
        self.person += has(sign::SPOKE | sign::ACTED | sign::OWNED | sign::WHO);
        self.likely += has(sign::KIN | sign::NAMED | sign::ADDRESSED);
        self.place += has(sign::PLACE);
        self.thing += has(sign::THING);
        self.towards += has(sign::TOWARDS);
        self.he += has(sign::HE);
        self.she += has(sign::SHE);
        self.first += has(sign::FIRST);
    }

    fn join(&mut self, other: Self) {
        self.person += other.person;
        self.likely += other.likely;
        self.place += other.place;
        self.thing += other.thing;
        self.towards += other.towards;
        self.he += other.he;
        self.she += other.she;
        self.first += other.first;
    }
}

/// Somebody, by every name that is safely theirs.
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub forms: Vec<usize>,
    sentences: Vec<u32>,
    evidence: Evidence,
    given: Option<u32>,
    family: Option<u32>,
    gender: char,
    /// Known by a husband's name.
    wife: bool,
    rank: Option<u8>,
    pub count: usize,
}

/// How often two names stand in one sentence.
fn together(one: &[u32], other: &[u32]) -> usize {
    let (mut a, mut b, mut both) = (0, 0, 0);
    while a < one.len() && b < other.len() {
        match one[a].cmp(&other[b]) {
            std::cmp::Ordering::Less => a += 1,
            std::cmp::Ordering::Greater => b += 1,
            std::cmp::Ordering::Equal => {
                both += 1;
                a += 1;
                b += 1;
            }
        }
    }
    both
}

/// Whether two names are named together too often to be one person. `share` is
/// how much of the rarer name's sentences may be shared by chance: a writer
/// who has said "Mary Garth" often says "Mary" again in the same breath, and
/// hardly ever "Mr. Garth".
fn are_two(one: &[u32], other: &[u32], share: usize) -> bool {
    let least = one.len().min(other.len());
    let both = together(one, other);
    both >= 2 && both * share >= least || both == 1 && least <= 12 && share >= 50
}

/// In how many sentences two names would meet if they fell on their pages by
/// chance, in hundredths of a sentence. A page here is a hundred sentences.
fn chance(one: &[u32], other: &[u32]) -> usize {
    const PAGE: u32 = 100;
    let (mut a, mut b, mut chance) = (0, 0, 0);
    while a < one.len() && b < other.len() {
        let page = (one[a] / PAGE).min(other[b] / PAGE);
        let on_it = |from: &[u32]| from.iter().take_while(|at| **at / PAGE == page).count();
        let (first, second) = (on_it(&one[a..]), on_it(&other[b..]));
        chance += first * second;
        a += first;
        b += second;
    }
    chance
}

fn merged(one: &[u32], other: &[u32]) -> Vec<u32> {
    let mut all = Vec::with_capacity(one.len() + other.len());
    all.extend_from_slice(one);
    all.extend_from_slice(other);
    all.sort_unstable();
    all.dedup();
    all
}

pub struct Joiner<'a> {
    scan: &'a Scan,
    pub forms: Vec<Form>,
    pub people: Vec<Person>,
}

/// Months, cities and virtues that are first names too.
const NAMES_TOO: [&str; 9] = [
    "may",
    "june",
    "april",
    "hope",
    "faith",
    "grace",
    "florence",
    "virginia",
    "christian",
];

/// Which of them are somebody in this novel: May Welland is, by her whole
/// name, and then so is May. Until a book says so, May is a month.
fn names_too(scan: &Scan) -> Vec<u32> {
    let words = &scan.words;
    let whole = |mention: &&Mention| match *mention.units() {
        [_] => mention.title.is_some(),
        [_, family] => {
            let family_at = family as usize;
            mention.title.is_none()
                && !words.is(family, kind::NEVER | kind::SITE)
                && words.small[family_at] < words.capital[family_at]
        }
        _ => false,
    };
    let mut found: HashMap<u32, usize> = HashMap::new();
    for mention in scan.mentions.iter().filter(whole) {
        *found.entry(mention.units[0]).or_default() += 1;
    }
    found.retain(|word, times| *times >= 3 && NAMES_TOO.contains(&&*words.text[*word as usize]));
    found.into_keys().collect()
}

/// Groups the mentions by how they are written.
fn forms(scan: &Scan) -> Vec<Form> {
    let names_too = names_too(scan);
    let mut index: HashMap<(Option<u8>, [u32; 4]), usize> = HashMap::new();
    let mut forms: Vec<Form> = Vec::new();
    for (number, mention) in scan.mentions.iter().enumerate() {
        let Some(mention) = trimmed(scan, &names_too, mention) else {
            continue;
        };
        // "Mr." and "Mister" are one title, and so are "Capt." and "Captain".
        let title = mention.title.map(settled);
        let at = *index.entry((title, mention.units)).or_insert_with(|| {
            forms.push(Form {
                title,
                units: mention.units().to_vec(),
                ..Form::default()
            });
            forms.len() - 1
        });
        let form = &mut forms[at];
        form.mentions.push(u32::try_from(number).unwrap_or(0));
        if form.sentences.last() != Some(&mention.sentence) {
            form.sentences.push(mention.sentence);
        }
        form.evidence.add(mention.signs);
    }
    forms
}

/// The number of the title's full spelling.
fn settled(number: u8) -> u8 {
    const SHORT: [(&str, &str); 14] = [
        ("mister", "mr"),
        ("m", "monsieur"),
        ("mme", "madame"),
        ("mlle", "mademoiselle"),
        ("fraulein", "fr\u{e4}ulein"),
        ("capt", "captain"),
        ("cap'n", "captain"),
        ("col", "colonel"),
        ("gen", "general"),
        ("lieut", "lieutenant"),
        ("sergt", "sergeant"),
        ("rev", "reverend"),
        ("dr", "doctor"),
        ("abbe", "abb\u{e9}"),
    ];
    let word = title(number).0;
    SHORT
        .iter()
        .find(|(short, _)| *short == word)
        .and_then(|(_, full)| TITLES.iter().position(|(title, _)| title == full))
        .and_then(|at| u8::try_from(at).ok())
        .unwrap_or(number)
}

/// Drops from the front of a name a word the sentence only began with, and
/// refuses the mention if nothing that could be a name is left.
fn trimmed(scan: &Scan, names_too: &[u32], mention: &Mention) -> Option<Mention> {
    let mut mention = mention.clone();
    let words = &scan.words;
    while mention.signs & sign::FIRST != 0
        && mention.units().len() > 1
        && words.is_ordinary(mention.units[0])
    {
        mention.units.rotate_left(1);
        mention.units[3] = 0;
        mention.signs &= !sign::FIRST;
    }
    // "Police Inspector Javert", "Cousin Ada": what he is, and then his name.
    while mention.units().len() > 1 && mention.title.is_none() {
        let word = mention.units[0];
        let title = words.title(word);
        if title.is_none()
            && !(words.small[word as usize] > 2 * words.capital[word as usize]
                && words.gender[word as usize] == '-')
        {
            break;
        }
        mention.title = title;
        mention.units.rotate_left(1);
        mention.units[3] = 0;
    }
    // "Swishtail Seminary", "the Pratzen Heights".
    if mention.units().len() > 1 && mention.title.is_none() {
        let last = *mention.units().last()? as usize;
        if words.small[last] > 2 * words.capital[last]
            && words.gender[mention.units[0] as usize] == '-'
        {
            return None;
        }
    }
    let units = mention.units();
    let only = *units.first()?;
    // "Mr. Mayor", "Monsieur le Baron", "Father Superior": an office.
    let last = *units.last()?;
    if units.len() == 1 && words.is_office(last) {
        return None;
    }
    if units.len() == 1 {
        if mention.title.is_none()
            && !names_too.contains(&only)
            && words.is(only, kind::NEVER | kind::PLAIN | kind::SITE | kind::EPITHET)
        {
            return None;
        }
        // "Mr. Speaker" and "Miss Paris" are people; "Lord God" is not.
        if mention
            .title
            .is_some_and(|number| title(number).0 == "lord")
            && words.is(only, kind::NEVER)
        {
            return None;
        }
        if mention.signs & sign::FIRST != 0 && words.is_ordinary(only) {
            return None;
        }
    } else if mention.title.is_none()
        && words.is(units[0], kind::NEVER)
        && !names_too.contains(&only)
        && words.gender[units[0] as usize] == '-'
    {
        return None;
    }
    Some(mention)
}

impl<'a> Joiner<'a> {
    pub fn new(scan: &'a Scan) -> Self {
        Self {
            forms: forms(scan),
            scan,
            people: Vec::new(),
        }
    }

    fn title(&self, form: usize) -> Option<Title> {
        self.forms[form].title.map(|number| title(number).1)
    }

    fn gender_of(&self, form: usize) -> char {
        let form_gender = self.title(form).map_or('-', |title| title.gender);
        if form_gender != '-' {
            return form_gender;
        }
        let form = &self.forms[form];
        // Only a given name says: "Rose" is a girl, "Mr. Rose" is not.
        if form.title.is_none() || form.units.len() > 1 {
            let by_name = self.scan.words.gender[form.units[0] as usize];
            if by_name != '-' {
                return by_name;
            }
        }
        judged(form.evidence)
    }

    /// Makes somebody new of a form.
    fn found(&mut self, form: usize, given: Option<u32>, family: Option<u32>) {
        let title = self.title(form);
        let person = Person {
            forms: vec![form],
            sentences: self.forms[form].sentences.clone(),
            evidence: self.forms[form].evidence,
            given,
            family,
            gender: self.gender_of(form),
            wife: title.is_some_and(|title| title.wife),
            rank: self.forms[form]
                .title
                .filter(|_| title.is_some_and(|title| title.rank)),
            count: self.forms[form].mentions.len(),
        };
        self.people.push(person);
    }

    fn add(&mut self, person: usize, form: usize) {
        let units = &self.forms[form].units;
        let last = units[units.len() - 1];
        if units.len() > 1
            && self.people[person].family.is_none()
            && !self.scan.words.is_patronymic(last)
        {
            self.people[person].family = Some(last);
        }
        let title = self.title(form);
        let gender = self.gender_of(form);
        let held = &self.forms[form];
        let person = &mut self.people[person];
        person.forms.push(form);
        person.sentences = merged(&person.sentences, &held.sentences);
        person.evidence.join(held.evidence);
        person.count += held.mentions.len();
        if person.gender == '-' {
            person.gender = gender;
        }
        person.wife |= title.is_some_and(|title| title.wife);
        if person.rank.is_none() && title.is_some_and(|title| title.rank) {
            person.rank = held.title;
        }
    }

    fn can_be(&self, person: usize, form: usize) -> bool {
        let held = &self.people[person];
        let gender = self.gender_of(form);
        if held.gender != '-' && gender != '-' && held.gender != gender {
            return false;
        }
        let units = &self.forms[form].units;
        let bare = self.forms[form].title.is_none() && units.len() == 1;
        let share = match (bare, held.given == Some(units[0])) {
            (true, true) => 3,
            (true, false) => 25,
            // "Harold Skimpole" and "Mr. Skimpole".
            (false, _) if held.given.is_some() && units.len() == 1 => 12,
            (false, _) => 50,
        };
        !are_two(&held.sentences, &self.forms[form].sentences, share)
    }

    /// The forms still to be placed that `wanted` picks out, most used first.
    fn waiting(&self, wanted: impl Fn(&Form) -> bool) -> Vec<usize> {
        let mut out: Vec<usize> = (0..self.forms.len())
            .filter(|form| wanted(&self.forms[*form]))
            .collect();
        out.sort_by_key(|form| (std::cmp::Reverse(self.forms[*form].mentions.len()), *form));
        out
    }

    pub fn join(&mut self) {
        self.join_whole_names();
        // A first name goes to its owner before any "Mr." is placed, so that
        // it can be seen who is spoken of beside whom.
        let mut placed = self.join_first_names();
        self.join_titled_names();
        placed.sort_unstable();
        self.part_ways();
        self.join_single_names(&placed);
        self.part_ways();
        self.join_lone_titles();
        self.join_pet_names();
        self.join_other_styles();
        self.join_who_never_meet();
    }

    /// "Rose" and "Miss Rose", "Thomas Hardie" and "Uncle Thomas". Where one
    /// person in the novel has a first name, it is the same person whatever is
    /// put before it.
    fn join_other_styles(&mut self) {
        let mut index = 0;
        while index < self.people.len() {
            if let Some(other) = self.in_another_style(index) {
                let gone = self.people.remove(index);
                let other = if other > index { other - 1 } else { other };
                for form in gone.forms {
                    self.add(other, form);
                }
                // Whoever stood before may be asked about again.
                index = 0;
            } else {
                index += 1;
            }
        }
    }

    /// Who somebody known only as "Miss Rose" is, if one other person has the
    /// name and has it for a first name.
    fn in_another_style(&self, index: usize) -> Option<usize> {
        let one = &self.people[index];
        let word = self.only_word(one)?;
        let gender = self.scan.words.gender[word as usize];
        // "King John" may be of another reign, and "Father Francis" a priest.
        let apart = |form: &usize| {
            self.forms[*form].title.is_none_or(|number| {
                title(number).1.wife
                    || matches!(
                        title_name(number),
                        "king" | "queen" | "emperor" | "father" | "mother" | "saint" | "st"
                    )
            })
        };
        if gender == '-' || one.forms.iter().any(apart) {
            return None;
        }
        let mut same = self.people.iter().enumerate().filter(|(at, person)| {
            *at != index
                && person
                    .forms
                    .iter()
                    .any(|form| self.forms[*form].units.contains(&word))
        });
        let (at, two) = same.next()?;
        let first = two.given == Some(word) || self.only_word(two) == Some(word);
        (same.next().is_none()
            && first
            && !matches!((one.gender, two.gender), ('m', 'f') | ('f', 'm'))
            && !are_two(&one.sentences, &two.sentences, 12))
        .then_some(at)
    }

    /// "Hugh" and "Mr. Sutherland", "Lord Colambre" and "Colambre": two who
    /// share a name, are on the same pages all through the book, and are next
    /// to never in one sentence. Two people met together that often would be.
    fn join_who_never_meet(&mut self) {
        while let Some((index, other)) = self.never_meet() {
            // The one named less is another name of the one named more.
            let (less, more) = if self.people[index].count < self.people[other].count {
                (index, other)
            } else {
                (other, index)
            };
            let gone = self.people.remove(less);
            let more = if more > less { more - 1 } else { more };
            for form in gone.forms {
                self.add(more, form);
            }
        }
    }

    /// The two there is most to say for, looked for again after every pair
    /// because what is known of one person has changed.
    fn never_meet(&self) -> Option<(usize, usize)> {
        let often: Vec<usize> = (0..self.people.len())
            .filter(|index| self.people[*index].count >= 8)
            .collect();
        let mut pairs = Vec::new();
        for (place, index) in often.iter().enumerate() {
            for other in &often[place + 1..] {
                if let Some((chance, sure)) = self.one_person(*index, *other) {
                    pairs.push((chance, sure, *index, *other));
                }
            }
        }
        pairs.sort_unstable();
        while let Some((_, sure, index, other)) = pairs.pop() {
            // Little to go by is enough only when it points one way.
            let touches = |at: usize| at == index || at == other;
            if sure || !pairs.iter().any(|(_, _, a, b)| touches(*a) || touches(*b)) {
                return Some((index, other));
            }
        }
        None
    }

    /// How often two would have met by chance, if they look to be one, and
    /// whether that was often enough to be sure of it. The measures come from
    /// thirteen novels whose people are known.
    fn one_person(&self, index: usize, other: usize) -> Option<(usize, bool)> {
        let (one, two) = (&self.people[index], &self.people[other]);
        let miss = |person: &Person| {
            person.forms.iter().any(|form| {
                self.title(*form)
                    .is_some_and(|title| title.gender == 'f' && title.family && !title.wife)
            })
        };
        // "Dilly Dedalus" may be a son or a daughter, and is not "Mr. Dedalus"
        // until something says which.
        let unsure = |named: &Person, other: &Person| {
            named.gender == '-' && named.given.is_some() && other.gender != '-'
        };
        if matches!((one.gender, two.gender), ('m', 'f') | ('f', 'm'))
            || unsure(one, two)
            || unsure(two, one)
            || one.wife != two.wife && (miss(one) || miss(two))
            || !self.share_a_name(one, two)
            || self.somebody_else_is(one, two)
            || self.somebody_else_is(two, one)
        {
            return None;
        }
        let chance = chance(&one.sentences, &two.sentences);
        let met = together(&one.sentences, &two.sentences) * 100;
        let differ =
            |one: Option<u32>, two: Option<u32>| one.is_some() && two.is_some() && one != two;
        // Two first names are one person's only when both are in steady use,
        // as Becky and Rebecca are, and not John and William Clayton.
        // "Pinch" was only taken for a first name.
        let surname = |lone: &Person, whole: &Person| {
            lone.forms.iter().all(|form| {
                let alone = &self.forms[*form].units;
                let last = alone.last();
                alone.len() == 1
                    && whole.forms.iter().any(|form| {
                        let units = &self.forms[*form].units;
                        units.len() > 1 && units.last() == last
                    })
            })
        };
        let steady = !differ(one.given, two.given)
            || one.count.min(two.count) >= 100
            || surname(one, two)
            || surname(two, one);
        if self.share_a_style(one, two) || steady && chance >= 1000 && met * 2 <= chance {
            return Some((chance, true));
        }
        if differ(one.given, two.given) || differ(one.family, two.family) {
            return None;
        }
        if one.given.is_some() && one.given == two.given && chance >= 300 && met * 5 <= chance * 2 {
            return Some((chance, true));
        }
        if chance >= 300 && met * 10 <= chance * 3 {
            return Some((chance, true));
        }
        (chance >= 150 && met == 0).then_some((chance, false))
    }

    /// Whether "Mr. Chuzzlewit" may be another of the family than `named`. The
    /// book means one of them by it, and how often they meet does not say who.
    fn somebody_else_is(&self, titled: &Person, named: &Person) -> bool {
        titled.given.is_none()
            && titled.family.is_some()
            && titled.forms.iter().all(|form| self.title(*form).is_some())
            && self.people.iter().any(|person| {
                person.count >= 8
                    && person.given.is_some()
                    && person.given != named.given
                    && person.family == titled.family
                    && person.wife == titled.wife
                    && person.gender == titled.gender
            })
    }

    /// "Sir Terence" and "Sir Terence O'Fay". Such a title goes with a first
    /// name, so the two are one man unless they are forever side by side.
    fn share_a_style(&self, one: &Person, two: &Person) -> bool {
        let styled = |person: &Person| {
            person
                .forms
                .iter()
                .filter(|form| self.title(**form).is_some_and(|title| !title.family))
                .map(|form| (self.forms[*form].title, self.forms[*form].units[0]))
                .collect::<Vec<_>>()
        };
        let other = styled(two);
        let least = one.sentences.len().min(two.sentences.len());
        styled(one).iter().any(|style| other.contains(style))
            && together(&one.sentences, &two.sentences) * 4 <= least
            && (one.family.is_none() || two.family.is_none() || one.family == two.family)
    }

    fn share_a_name(&self, one: &Person, two: &Person) -> bool {
        one.forms.iter().any(|form| {
            self.forms[*form].units.iter().any(|unit| {
                two.forms
                    .iter()
                    .any(|other| self.forms[*other].units.contains(unit))
            })
        })
    }

    /// "Elizabeth Bennet", "Mr. Charles Bingley", "Anna Pavlovna Scherer".
    fn join_whole_names(&mut self) {
        for form in self.waiting(|form| form.units.len() > 1) {
            let units = self.forms[form].units.clone();
            let (first, last) = (units[0], units[units.len() - 1]);
            let title = self.title(form);
            let wife = title.is_some_and(|title| title.wife);
            let mut found = Vec::new();
            for (index, person) in self.people.iter().enumerate() {
                let same = person.forms.iter().any(|held| {
                    let held = &self.forms[*held].units;
                    held.len() > 1
                        && (*held == units
                            || held[0] == first && held[held.len() - 1] == last
                            // A first name and a second, without the third.
                            || held.len() != units.len() && held.iter().zip(&units).all(|(a, b)| a == b))
                });
                if !same {
                    continue;
                }
                // "Mrs. John Dashwood" is not John, and Sir Pitt Crawley is
                // not Mr. Pitt Crawley.
                let her_own = self.scan.words.gender[first as usize] == 'f'
                    || person.gender == 'f' && !person.wife && wife
                    || person.wife && !wife && self.gender_of(form) == 'f';
                let knight = |name: &str| {
                    self.forms[form]
                        .title
                        .is_some_and(|number| title_name(number) == name)
                        || person.forms.iter().any(|held| {
                            self.forms[*held]
                                .title
                                .is_some_and(|number| title_name(number) == name)
                        })
                };
                if (person.wife == wife || her_own) && !(knight("sir") && knight("mr")) {
                    found.push(index);
                }
            }
            if let [only] = found[..] {
                if self.can_be(only, form) {
                    self.add(only, form);
                }
                continue;
            }
            if found.len() < 2 {
                let given =
                    (!wife || self.scan.words.gender[first as usize] != 'm').then_some(first);
                let family = (!self.scan.words.is_patronymic(last)).then_some(last);
                self.found(form, given, family);
            }
        }
    }

    /// "Mr. Darcy", "Lady Catherine", "Aunt Polly".
    fn join_titled_names(&mut self) {
        for form in self.waiting(|form| form.units.len() == 1 && form.title.is_some()) {
            let Some(kind) = self.title(form) else {
                continue;
            };
            let word = self.forms[form].units[0];
            let number = self.forms[form].title;
            let is_miss = kind.gender == 'f' && kind.family && !kind.wife && !kind.rank;
            let is_given = self.people.iter().any(|person| person.given == Some(word));
            let is_family = self.people.iter().any(|person| person.family == Some(word));
            // "Miss Eliza" and "Prince Andrew" name somebody's own name;
            // "Mr. George" may do either.
            let by_given = !kind.family || is_given && !is_family;
            let mut found: Vec<usize> = Vec::new();
            for (index, person) in self.people.iter().enumerate() {
                let named = if by_given {
                    person.given == Some(word)
                        || !kind.family
                            && person.family == Some(word)
                            && person
                                .forms
                                .iter()
                                .any(|held| self.forms[*held].title == number)
                } else {
                    person.family == Some(word)
                };
                if !named
                    || person.wife != kind.wife
                        && (person.wife || kind.wife && !self.wears(index, kind))
                {
                    continue;
                }
                if let (Some(rank), true, Some(number)) = (person.rank, kind.rank, number) {
                    if rank != number {
                        continue;
                    }
                }
                if self.can_be(index, form) {
                    found.push(index);
                }
            }
            if found.len() > 1 {
                // "Captain Osborne" is the Osborne who is called Captain.
                let titled: Vec<usize> = found
                    .iter()
                    .copied()
                    .filter(|person| {
                        self.people[*person]
                            .forms
                            .iter()
                            .any(|held| self.forms[*held].title == number)
                    })
                    .collect();
                if titled.len() == 1 {
                    found = titled;
                }
            }
            if kind.gender == 'm' && !by_given {
                // Where a son goes by his first name, "Mr. Osborne" is his
                // father more often than not; and of two men of one name
                // neither can be told from it.
                let men = self
                    .people
                    .iter()
                    .filter(|person| {
                        person.family == Some(word) && person.gender != 'f' && !person.wife
                    })
                    .count();
                found.retain(|person| self.wears_number(*person, number) || men < 2);
            }
            // A family with several daughters calls the eldest Miss Bennet,
            // and which of them that is cannot be read off the names.
            let family = self
                .people
                .iter()
                .filter(|person| {
                    person.family == Some(word) && !person.wife && person.gender != 'm'
                })
                .count();
            if is_miss
                && !by_given
                && family > 1
                && found.len() == 1
                && !self.wears_number(found[0], number)
            {
                found.clear();
            }
            match found[..] {
                [only] => self.add(only, form),
                _ => {
                    if by_given {
                        self.found(form, Some(word), None);
                    } else {
                        self.found(form, None, Some(word));
                    }
                }
            }
        }
    }

    fn wears(&self, person: usize, kind: Title) -> bool {
        self.people[person]
            .forms
            .iter()
            .any(|held| self.title(*held).is_some_and(|title| title == kind))
    }

    fn wears_number(&self, person: usize, number: Option<u8>) -> bool {
        self.people[person]
            .forms
            .iter()
            .any(|held| self.forms[*held].title == number)
    }

    /// "Elizabeth", when there is one Elizabeth it can be. Returns the forms
    /// that were placed.
    fn join_first_names(&mut self) -> Vec<usize> {
        let mut placed = Vec::new();
        for form in self.waiting(|form| form.units.len() == 1 && form.title.is_none()) {
            let word = self.forms[form].units[0];
            let known: Vec<usize> = (0..self.people.len())
                .filter(|person| self.people[*person].given == Some(word))
                .collect();
            if self.people.iter().any(|person| person.family == Some(word)) {
                continue;
            }
            let mut found: Vec<usize> = known
                .into_iter()
                .filter(|person| self.can_be(*person, form))
                .collect();
            if found.len() > 1 {
                found.sort_by_key(|person| std::cmp::Reverse(self.people[*person].count));
                if self.people[found[0]].count >= 6 * self.people[found[1]].count {
                    found.truncate(1);
                }
            }
            if let [only] = found[..] {
                self.add(only, form);
                placed.push(form);
            }
        }
        placed
    }

    /// "Elizabeth", "Darcy", "Heathcliff".
    fn join_single_names(&mut self, placed: &[usize]) {
        for form in self.waiting(|form| form.units.len() == 1 && form.title.is_none()) {
            if placed.binary_search(&form).is_ok() {
                continue;
            }
            let word = self.forms[form].units[0];
            let has = |person: &Person| person.given == Some(word) || person.family == Some(word);
            let known: Vec<usize> = (0..self.people.len())
                .filter(|person| has(&self.people[*person]))
                .collect();
            let mut found: Vec<usize> = known
                .iter()
                .copied()
                .filter(|person| self.can_be(*person, form))
                .collect();
            let given: Vec<usize> = found
                .iter()
                .copied()
                .filter(|person| self.people[*person].given == Some(word))
                .collect();
            if !given.is_empty() {
                found = given;
            } else if found.len() > 1 {
                // A family's name by itself is a man's, in these books, when
                // there is only the one man it could be.
                let men: Vec<usize> = found
                    .iter()
                    .copied()
                    .filter(|person| self.people[*person].gender == 'm')
                    .collect();
                if men.len() == 1 {
                    found = men;
                }
            }
            if found.len() > 1 {
                // One of them so much more than the rest that the bare name
                // can hardly be anybody else.
                found.sort_by_key(|person| std::cmp::Reverse(self.people[*person].count));
                if self.people[found[0]].count >= 8 * self.people[found[1]].count {
                    found.truncate(1);
                }
            }
            match found[..] {
                [only] => self.add(only, form),
                [] if known.is_empty() || known.iter().all(|person| self.people[*person].wife) => {
                    self.found(form, Some(word), None);
                }
                // Used far more than any of them: whoever it is, it is not one
                // of these. Javert, and the four who once say "Monsieur Javert".
                _ if known.iter().all(|person| {
                    self.people[*person].count * 5 < self.forms[form].mentions.len()
                }) =>
                {
                    self.found(form, None, Some(word));
                }
                // Seen beside every one of them, and named more often than
                // any: somebody else again. "Maypole Hugh" is Hugh, but the
                // Maypole he works at took that name for its own.
                [] if known.iter().all(|person| {
                    self.people[*person].count * 2 < self.forms[form].mentions.len()
                }) =>
                {
                    self.found(form, None, Some(word));
                }
                // Could be more than one of a family. A first name shared by
                // two is still the name of somebody met again and again.
                _ if known.iter().all(|person| {
                    self.people[*person].given == Some(word)
                        && self.people[*person].family.is_some()
                }) =>
                {
                    self.found(form, Some(word), None);
                }
                _ => {}
            }
        }
    }

    /// "Monsieur Danglars" and "Baron Danglars", once it is known that the
    /// book has one man it calls Danglars.
    fn join_lone_titles(&mut self) {
        let mut index = 0;
        while index < self.people.len() {
            let person = &self.people[index];
            let alone = person.given.is_none()
                && !person.wife
                && person.gender == 'm'
                && person.forms.iter().all(|form| {
                    self.forms[*form].title.is_some() && self.forms[*form].units.len() == 1
                });
            let Some(word) = person.family.filter(|_| alone) else {
                index += 1;
                continue;
            };
            let mut others = (0..self.people.len()).filter(|other| {
                let held = &self.people[*other];
                *other != index
                    && (held.family == Some(word)
                        || held.given == Some(word) && held.family.is_none())
                    && held.gender != 'f'
                    && !held.wife
                    && held.forms.iter().any(|form| {
                        self.forms[*form].title.is_none() || self.forms[*form].units.len() > 1
                    })
            });
            let only = others
                .next()
                .filter(|_| others.next().is_none())
                .filter(|other| {
                    let held = &self.people[*other];
                    held.count > person.count && !are_two(&held.sentences, &person.sentences, 12)
                });
            let Some(other) = only else {
                index += 1;
                continue;
            };
            let gone = self.people.remove(index);
            let other = if other > index { other - 1 } else { other };
            for form in gone.forms {
                self.add(other, form);
            }
        }
    }

    /// Looks again at every "Captain Lydgate" now that more is known of the
    /// Lydgate it was given to, and takes it back if the two are spoken of
    /// side by side.
    fn part_ways(&mut self) {
        for index in 0..self.people.len() {
            let held = self.people[index].forms.clone();
            for form in held {
                if self.people[index].forms.len() < 2
                    || self.forms[form].units.len() > 1
                    || self.forms[form].title.is_none()
                {
                    continue;
                }
                let rest = self.people[index]
                    .forms
                    .iter()
                    .filter(|other| **other != form)
                    .fold(Vec::new(), |all, other| {
                        merged(&all, &self.forms[*other].sentences)
                    });
                if !are_two(&rest, &self.forms[form].sentences, 12) {
                    continue;
                }
                let word = self.forms[form].units[0];
                let person = &mut self.people[index];
                person.forms.retain(|other| *other != form);
                person.sentences = rest;
                person.count -= self.forms[form].mentions.len();
                let (given, family) = if person.given == Some(word) {
                    (Some(word), None)
                } else {
                    (None, Some(word))
                };
                self.found(form, given, family);
            }
        }
    }

    /// "Eliza Bennet" and "Elizabeth Bennet".
    fn join_pet_names(&mut self) {
        let full = |word: u32| -> Option<&'static str> {
            let text = &*self.scan.words.text[word as usize];
            PET.iter()
                .find(|(pet, _)| *pet == text)
                .map(|(_, full)| *full)
        };
        let mut index = 0;
        while index < self.people.len() {
            let person = &self.people[index];
            // These are as often the whole of somebody's name, so one that
            // stands alone is not taken for somebody else's.
            let one = self.only_word(person);
            let alone = person.family.is_none() || one.is_some();
            let own = |word: u32| {
                let text = &*self.scan.words.text[word as usize];
                OWN_PET.split_whitespace().any(|own| own == text)
            };
            let given = person.given.or(one).filter(|word| !alone || !own(*word));
            let untitled = self.goes_by_given(person)
                || one.is_some_and(|_| {
                    let bare = |form: &usize| self.forms[*form].title.is_none();
                    person.forms.iter().any(bare)
                });
            let same = given.and_then(full).and_then(|name| {
                // The whole name before another short one: Lizzy is Elizabeth
                // and not Lizzie, whom the book has twice.
                let called = |whole: bool| {
                    let mut same = (0..self.people.len()).filter(|other| {
                        let held = &self.people[*other];
                        *other != index
                            // Somebody named twice is not whom a short name
                            // on every page is short for.
                            && (!alone || held.count * 2 >= person.count)
                            && self.goes_by_given(held)
                            && (alone || held.family.is_some() && held.family == person.family)
                            && held.given.is_some_and(|word| {
                                if whole {
                                    &*self.scan.words.text[word as usize] == name && untitled
                                } else {
                                    !alone && full(word) == Some(name) && untitled
                                }
                            })
                    });
                    same.next().filter(|_| same.next().is_none())
                };
                called(true).or_else(|| called(false))
            });
            // The two may well meet in a sentence: the story says Elizabeth
            // and the mother in it says Lizzy.
            let share = if alone { 6 } else { 12 };
            if let Some(other) = same
                .filter(|other| !are_two(&self.people[*other].sentences, &person.sentences, share))
            {
                let gone = self.people.remove(index);
                let other = if other > index { other - 1 } else { other };
                for form in gone.forms {
                    self.add(other, form);
                }
                // The one that took it in may now be before this place.
                continue;
            }
            index += 1;
        }
    }

    /// The one word somebody is ever called by, as Lizzy and Miss Lizzy are.
    fn only_word(&self, person: &Person) -> Option<u32> {
        let word = *self.forms[*person.forms.first()?].units.first()?;
        person
            .forms
            .iter()
            .all(|form| self.forms[*form].units == [word])
            .then_some(word)
    }

    /// Whether somebody is called by a first name with no title before it.
    /// Lady Catherine is not, and is nobody's Kate.
    fn goes_by_given(&self, person: &Person) -> bool {
        person.forms.iter().any(|form| {
            let form = &self.forms[*form];
            form.title.is_none() && form.units.first().copied() == person.given
        })
    }

    /// Whether the notes say this is somebody and not somewhere.
    pub fn is_person(&self, person: &Person, least: usize) -> bool {
        let evidence = person.evidence;
        let titled: usize = person
            .forms
            .iter()
            .filter(|form| self.forms[**form].title.is_some())
            .map(|form| self.forms[*form].mentions.len())
            .sum();
        let whole = person
            .forms
            .iter()
            .any(|form| self.forms[*form].units.len() > 1);
        if person.count
            < if titled * 2 > person.count {
                least.min(3)
            } else {
                least
            }
        {
            return false;
        }
        let words = &self.scan.words;
        // "A volume of Mr. Addison", "as Dr. Johnson says": a famous name is
        // somebody in the novel only if they are seen to do something in it.
        if !whole
            && evidence.person < (person.count / 4).max(4)
            && person.gender != 'f'
            && person
                .forms
                .iter()
                .all(|form| words.is(self.forms[*form].units[0], kind::FAME))
        {
            return false;
        }
        // "Older than King George", "in Queen Anne's time": a date.
        let reigns = |form: &usize| {
            let form = &self.forms[*form];
            form.title
                .is_some_and(|number| matches!(title_name(number), "king" | "queen" | "emperor"))
                && REIGNS.contains(&&*words.text[form.units[0] as usize])
        };
        if evidence.person < (person.count / 3).max(4)
            && person.count < 15
            && reigns(&person.forms[0])
        {
            return false;
        }
        // One word, and the book writes it small as often as not.
        if titled == 0 && !whole {
            let word = self.forms[person.forms[0]].units[0];
            if words.small[word as usize] * 3 > words.capital[word as usize] {
                return false;
            }
        }
        let given = person
            .given
            .is_some_and(|word| words.gender[word as usize] != '-')
            || person.forms.iter().any(|form| {
                // A father's name is nobody's but a person's.
                self.forms[*form]
                    .units
                    .get(1)
                    .is_some_and(|word| words.gender[*word as usize] != '-')
            });
        let pronoun = evidence.he.max(evidence.she) / 2;
        let mut for_it = 3 * evidence.person + evidence.likely + 2 * titled + pronoun;
        if given {
            for_it += person.count / 4;
        }
        let mut against = 3 * evidence.place + 3 * evidence.thing + evidence.towards / 3;
        // "The Hatter" says and does as much as anybody with a name does.
        if evidence.person * 10 >= person.count * 3 {
            against -= 3 * evidence.thing;
        }
        if titled == 0 && !whole && !given && evidence.person * 9 < person.count {
            against += person.count / 10;
        }
        // A sentence that names somebody goes on with "he" or "she" far more
        // often than one that names a town, whatever else the word is next to.
        let gone_on_with = evidence.he.max(evidence.she);
        let one_of_two = gone_on_with >= 4 * evidence.he.min(evidence.she);
        let like_a_person = gone_on_with * 6 >= person.count && one_of_two || titled > 1;
        if like_a_person && evidence.place * 10 <= person.count {
            against /= 2;
        }
        let strong = evidence.person + titled + evidence.likely / 4 + usize::from(given) * 2;
        strong >= 3 && for_it >= 3 && for_it * 2 >= 3 * against
    }
}

fn title_name(number: u8) -> &'static str {
    title(number).0
}

fn judged(evidence: Evidence) -> char {
    let (he, she) = (evidence.he, evidence.she);
    if he >= 4 && he >= 4 * she {
        'm'
    } else if she >= 4 && she >= 4 * he {
        'f'
    } else {
        '-'
    }
}

#[cfg(test)]
mod tests;
