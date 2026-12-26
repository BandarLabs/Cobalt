//! What the theatre can be asked: which plays suit a company, where only two
//! people speak, and who has the long speeches. No drawing and no taps, only
//! the answers.

use crate::finds::minutes;
use crate::library::{self, Kind, Play, Sex};

/// The plays a list holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shelf {
    Kind(Kind),
    OneAct,
    Verse,
    Author(&'static str),
}

impl Shelf {
    pub const fn title(self) -> &'static str {
        match self {
            Self::Kind(Kind::Tragedy) => "Tragedies",
            Self::Kind(Kind::Comedy) => "Comedies",
            Self::Kind(Kind::History) => "Histories",
            Self::Kind(Kind::Drama) => "Dramas",
            Self::OneAct => "One act",
            Self::Verse => "In verse",
            Self::Author(author) => author,
        }
    }

    fn holds(self, play: &Play) -> bool {
        match self {
            Self::Kind(kind) => play.kind == kind,
            Self::OneAct => play.acts <= 1 && play.minutes() < 90,
            Self::Verse => play.in_verse,
            Self::Author(author) => play.author == author,
        }
    }

    /// Its plays, by author and then by title.
    pub fn plays(self) -> Vec<&'static Play> {
        let mut plays: Vec<_> = library::all()
            .iter()
            .filter(|play| self.holds(play))
            .collect();
        in_order(&mut plays);
        plays
    }
}

/// A title without the article that opens it, which is how a shelf is kept.
pub fn filed(title: &str) -> &str {
    ["The ", "A ", "An "]
        .iter()
        .find_map(|article| title.strip_prefix(article))
        .unwrap_or(title)
}

fn in_order(plays: &mut [&'static Play]) {
    plays.sort_by_key(|play| {
        (
            library::surname(play.author),
            play.author,
            filed(play.title),
        )
    });
}

/// Everybody who wrote a play here, by surname, with how many there are.
pub fn authors() -> Vec<(&'static str, usize)> {
    let mut authors: Vec<(&'static str, usize)> = Vec::new();
    for play in library::all() {
        match authors
            .iter_mut()
            .find(|(author, _)| *author == play.author)
        {
            Some((_, count)) => *count += 1,
            None => authors.push((play.author, 1)),
        }
    }
    authors.sort_by_key(|(author, _)| (library::surname(author), *author));
    authors
}

/// A name with the surname first, as an index has it.
pub fn indexed(author: &str) -> String {
    let surname = library::surname(author);
    let given = author.strip_suffix(surname).unwrap_or_default().trim();
    if given.is_empty() || author.contains(" and ") {
        author.to_owned()
    } else {
        format!("{surname}, {given}")
    }
}

/// How long something is wanted.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Span(pub usize);

impl Span {
    /// The least and the most minutes of each step, for plays.
    const PLAYS: [(u32, u32); 5] = [(0, 9999), (0, 30), (31, 90), (91, 150), (151, 9999)];
    /// The same for scenes for two, and for speeches.
    const SCENES: [(u32, u32); 4] = [(0, 9999), (0, 3), (4, 7), (8, 9999)];
    const SPEECHES: [(u32, u32); 4] = [(0, 9999), (0, 1), (2, 2), (3, 9999)];

    fn holds(self, steps: &[(u32, u32)], minutes: u32) -> bool {
        steps
            .get(self.0)
            .is_none_or(|(least, most)| (*least..=*most).contains(&minutes))
    }
}

pub const PLAY_SPANS: [&str; 5] = ["Any length", "To 30 min", "To 90", "To 150", "Longer"];
pub const SCENE_SPANS: [&str; 4] = ["Any length", "To 3 min", "4 to 7", "8 and longer"];
pub const SPEECH_SPANS: [&str; 4] = ["Any length", "1 min", "2 min", "3 and longer"];
pub const COMPANY_KINDS: [&str; 5] = ["Any kind", "Comedy", "Tragedy", "One act", "Verse"];

/// The actors there are, and what they would like to play.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Company {
    pub men: usize,
    pub women: usize,
    pub span: Span,
    pub kind: usize,
}

/// The most of either that can be asked for.
pub const MOST_ACTORS: usize = 20;

impl Default for Company {
    fn default() -> Self {
        Self {
            men: 2,
            women: 2,
            span: Span::default(),
            kind: 0,
        }
    }
}

impl Company {
    /// The plays that can be cast without anybody taking two parts, the ones
    /// that have something for the most of the company first.
    pub fn plays(self) -> Vec<&'static Play> {
        let mut plays: Vec<_> = library::all()
            .iter()
            .filter(|play| {
                let [men, women, any] = play.company();
                men <= self.men
                    && women <= self.women
                    && men + women + any <= self.men + self.women
                    && self.span.holds(&Span::PLAYS, play.minutes())
                    && match self.kind {
                        1 => play.kind == Kind::Comedy,
                        2 => play.kind == Kind::Tragedy,
                        3 => Shelf::OneAct.holds(play),
                        4 => play.in_verse,
                        _ => true,
                    }
            })
            .collect();
        plays.sort_by_key(|play| {
            let wanted: usize = play.company().iter().sum();
            (std::cmp::Reverse(wanted), filed(play.title))
        });
        plays
    }
}

pub const TWO: [&str; 4] = ["Any two", "Two women", "Two men", "A man and a woman"];
pub const WHO: [&str; 3] = ["Anybody", "Women", "Men"];

/// A scene for two or a speech, by the play it is in and its place in the
/// play's own list.
pub type Found = (&'static Play, usize);

/// One from every play before a second from any, so that a list of a thousand
/// opens on a page of different plays.
fn dealt(mut found: Vec<(usize, Found)>) -> Vec<Found> {
    found.sort_by_key(|(round, (play, _))| {
        (
            *round,
            library::surname(play.author),
            play.author,
            filed(play.title),
        )
    });
    found.into_iter().map(|(_, found)| found).collect()
}

/// The scenes for two, of the whole library or of one play.
pub fn duets(two: usize, span: Span, of: Option<&str>) -> Vec<Found> {
    let mut found = Vec::new();
    for play in library::all() {
        if of.is_some_and(|id| id != play.id) {
            continue;
        }
        let mut here: Vec<usize> = (0..play.scenes.len())
            .filter(|scene| {
                let scene = &play.scenes[*scene];
                let sexes = scene
                    .who
                    .map(|who| play.persons.get(who).map_or(Sex::Any, |who| who.sex));
                span.holds(&Span::SCENES, minutes(scene.words))
                    && match two {
                        1 => sexes == [Sex::Woman; 2],
                        2 => sexes == [Sex::Man; 2],
                        3 => sexes.contains(&Sex::Man) && sexes.contains(&Sex::Woman),
                        _ => true,
                    }
            })
            .collect();
        if of.is_none() {
            here.sort_by_key(|scene| std::cmp::Reverse(play.scenes[*scene].words));
        }
        found.extend(here.into_iter().enumerate().map(|(round, scene)| {
            // The scenes of one play stay in the order of the play.
            (round, (play, scene))
        }));
    }
    dealt(found)
}

/// The long speeches, of the whole library or of one play.
pub fn speeches(who: usize, span: Span, of: Option<&str>) -> Vec<Found> {
    let mut found = Vec::new();
    for play in library::all() {
        if of.is_some_and(|id| id != play.id) {
            continue;
        }
        let here = (0..play.speeches.len()).filter(|speech| {
            let speech = &play.speeches[*speech];
            let sex = play.persons.get(speech.who).map_or(Sex::Any, |who| who.sex);
            span.holds(&Span::SPEECHES, minutes(speech.words))
                && match who {
                    1 => sex == Sex::Woman,
                    2 => sex == Sex::Man,
                    _ => true,
                }
        });
        found.extend(
            here.enumerate()
                .map(|(round, speech)| (round, (play, speech))),
        );
    }
    dealt(found)
}

/// How many there are and the shortest and the longest, in minutes.
pub fn measured(words: impl Iterator<Item = u32>) -> (usize, u32, u32) {
    let (mut count, mut least, mut most) = (0, u32::MAX, 0);
    for words in words {
        count += 1;
        least = least.min(minutes(words));
        most = most.max(minutes(words));
    }
    (count, if count == 0 { 0 } else { least }, most)
}

/// "9 men, 4 women and 2 parts for anybody".
pub fn company(play: &Play) -> String {
    let [men, women, any] = play.company();
    let some = |count: usize, one: &str, many: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{count} {many}")),
    };
    [
        some(men, "man", "men"),
        some(women, "woman", "women"),
        some(any, "other", "others"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// "A tragedy in five acts, in verse".
pub fn sort(play: &Play) -> String {
    let kind = match play.kind {
        Kind::Tragedy => "A tragedy",
        Kind::Comedy => "A comedy",
        Kind::History => "A history",
        Kind::Drama => "A play",
    };
    let acts = [
        "",
        "one act",
        "two acts",
        "three acts",
        "four acts",
        "five acts",
        "six acts",
        "seven acts",
    ];
    let acts = acts
        .get(usize::try_from(play.acts).unwrap_or(0))
        .copied()
        .unwrap_or_default();
    let verse = if play.in_verse { ", in verse" } else { "" };
    if acts.is_empty() {
        format!("{kind}{verse}")
    } else {
        format!("{kind} in {acts}{verse}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_play_a_company_is_offered_can_be_cast_from_it() {
        let company = Company {
            men: 3,
            women: 2,
            ..Company::default()
        };
        let plays = company.plays();
        assert!(plays.len() > 3);
        for play in &plays {
            let [men, women, any] = play.company();
            assert!(
                men <= 3 && women <= 2 && men + women + any <= 5,
                "{}",
                play.id
            );
        }
        let wanted = |play: &Play| play.company().iter().sum::<usize>();
        assert!(plays.windows(2).all(|two| wanted(two[0]) >= wanted(two[1])));
    }

    #[test]
    fn scenes_for_two_women_have_two_women_in_them() {
        let found = duets(1, Span(1), None);
        assert!(!found.is_empty());
        for (play, scene) in found {
            let scene = &play.scenes[scene];
            assert!(minutes(scene.words) <= 3);
            assert!(scene
                .who
                .iter()
                .all(|who| play.persons[*who].sex == Sex::Woman));
        }
    }

    #[test]
    fn a_list_of_scenes_opens_with_one_from_each_play() {
        let found = duets(0, Span(0), None);
        let mut first: Vec<_> = found.iter().take(30).map(|(play, _)| play.id).collect();
        first.dedup();
        assert_eq!(first.len(), 30);
        let speeches = speeches(0, Span(0), None);
        assert!(speeches.len() > found.len() / 4);
    }

    #[test]
    fn the_scenes_of_one_play_are_in_the_order_of_the_play() {
        let found = duets(0, Span(0), Some("hedda"));
        assert!(found.len() > 2);
        assert!(found.windows(2).all(|two| two[0].1 < two[1].1));
    }

    #[test]
    fn an_index_has_the_surname_first() {
        assert_eq!(indexed("Anton Chekhov"), "Chekhov, Anton");
        assert_eq!(indexed("Euripides"), "Euripides");
        assert_eq!(filed("The Way of the World"), "Way of the World");
    }
}
