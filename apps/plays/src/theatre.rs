//! The front of the theatre, its lists, and the title page of a play: what is
//! on them, and what a tap on them does.

use crate::bills::{self, Bill, Control, Entry, Front, Role, Roll};
use crate::finds::{self, minutes};
use crate::hall::{self, Company, Shelf, Span};
use crate::library::{self, Kind, Play};
use crate::press;
use crate::script::Script;
use crate::{Plays, Route, Wish, BUNDLED};
use kobo_sdk::prelude::*;
use kobo_sdk::{action_id, BannerLevel, Glyph};
use std::collections::HashMap;

/// What a place on a drawn page does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Tap {
    /// Opens the play that was read last at its place.
    Resume,
    /// Shows the title page of a play.
    Bill(String),
    Shelf(Shelf),
    Company,
    Authors,
    Mine,
    Duets,
    Speeches,
    Add,
    /// Takes a part, by its name.
    Part(String),
    /// Reads without one.
    NoPart,
    /// A line of choices and the one that was tapped.
    Choose(Line, usize),
    Men(bool),
    Women(bool),
    Found(Piece),
}

/// The lines of choices over the lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Line {
    CompanySpan,
    CompanyKind,
    Two,
    SceneSpan,
    Who,
    SpeechSpan,
}

/// A stretch of a play to work on: a scene for two, or one long speech.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Piece {
    pub id: String,
    pub start: u32,
    pub end: u32,
    /// One name for a speech and two for a scene.
    pub names: Vec<String>,
    pub words: u32,
    pub place: String,
    pub opening: String,
}

/// What has been chosen on the lists.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Asked {
    pub company: Company,
    pub two: usize,
    pub scene_span: Span,
    pub who: usize,
    pub speech_span: Span,
    /// The one play whose scenes or speeches are listed.
    pub of: Option<String>,
}

/// What a page is drawn from. Kept between two draws of the same page, so a
/// tap finds what was under it.
pub(crate) type Taps = HashMap<ActionId, Tap>;

/// The parts of a play its title page needs, wherever they come from.
struct Subject {
    title: String,
    author: String,
    sort: String,
    translator: String,
    roles: Vec<Role>,
    facts: Vec<String>,
    has_scenes: bool,
    has_speeches: bool,
}

impl Plays {
    fn tap(&mut self, name: impl Into<String>, tap: Tap) -> String {
        let name = name.into();
        self.taps.insert(action_id(&name), tap);
        name
    }

    /// Everything on the reader: what the owner sent, what was fetched, and
    /// the six that were here from the start.
    fn on_reader(&self) -> usize {
        BUNDLED.len() + self.saved.shelf.len() + self.saved.kept.len()
    }

    fn front_page(&mut self) -> Front {
        self.taps.clear();
        let all = library::all();
        let open = self.saved.last.clone().and_then(|id| {
            let place = self.saved.place(&id)?;
            let title = self.title_of(&id);
            let part = match place.part.as_str() {
                "" => String::new(),
                part => format!("Your part: {part}"),
            };
            let author = library::find(&id).map_or("", |play| play.author);
            (!title.is_empty()).then(|| (title, author.to_owned(), part))
        });
        self.tap("open", Tap::Resume);
        let first_six = BUNDLED
            .iter()
            .map(|play| {
                let name = self.tap(format!("bill-{}", play.id), Tap::Bill(play.id.to_owned()));
                (name, play.title.to_owned())
            })
            .collect();
        let scenes = hall::measured(
            all.iter()
                .flat_map(|play| play.scenes.iter().map(|scene| scene.words)),
        );
        let speeches = hall::measured(
            all.iter()
                .flat_map(|play| play.speeches.iter().map(|speech| speech.words)),
        );
        self.tap("duets", Tap::Duets);
        self.tap("speeches", Tap::Speeches);
        let of = |shelf: Shelf| shelf.plays().len().to_string();
        let mine = self.on_reader().to_string();
        let index = [
            ("company", "By company", String::new(), Tap::Company),
            (
                "tragedies",
                "Tragedies",
                of(Shelf::Kind(Kind::Tragedy)),
                Tap::Shelf(Shelf::Kind(Kind::Tragedy)),
            ),
            (
                "comedies",
                "Comedies",
                of(Shelf::Kind(Kind::Comedy)),
                Tap::Shelf(Shelf::Kind(Kind::Comedy)),
            ),
            (
                "histories",
                "Histories",
                of(Shelf::Kind(Kind::History)),
                Tap::Shelf(Shelf::Kind(Kind::History)),
            ),
            (
                "dramas",
                "Dramas",
                of(Shelf::Kind(Kind::Drama)),
                Tap::Shelf(Shelf::Kind(Kind::Drama)),
            ),
            (
                "one-act",
                "One act",
                of(Shelf::OneAct),
                Tap::Shelf(Shelf::OneAct),
            ),
            (
                "verse",
                "In verse",
                of(Shelf::Verse),
                Tap::Shelf(Shelf::Verse),
            ),
            (
                "authors",
                "Authors",
                hall::authors().len().to_string(),
                Tap::Authors,
            ),
            ("mine", "On the reader", mine, Tap::Mine),
            ("add", "Add a script", String::new(), Tap::Add),
        ]
        .into_iter()
        .map(|(action, label, figure, tap)| {
            self.tap(action, tap);
            (action, label.to_owned(), figure)
        })
        .collect();
        Front {
            plays: all.len() + self.saved.shelf.len(),
            kept: self.on_reader(),
            open,
            shelf: first_six,
            scenes,
            speeches,
            index,
        }
    }

    pub(crate) fn front(&mut self, context: &mut Context) -> Screen {
        let mut top = ScreenBuilder::new("plays").top_bar("Plays");
        let is_plain = self.notice.is_none() && !self.desk.is_busy();
        if let Some((level, words)) = &self.notice {
            top = top.banner(*level, words.as_str());
        } else if self.desk.is_busy() {
            top = top.banner(BannerLevel::Info, "Adding a script from your computer.");
        }
        let front = self.front_page();
        let metrics = context.metrics();
        let printed = self
            .press
            .print(context, metrics, top.clone(), is_plain, |face, m, room| {
                bills::front(face, m, room, &front)
            });
        match printed {
            Some(screen) if is_plain => press::bare(screen.build()),
            Some(screen) => screen.build(),
            None => top
                .rows(
                    front
                        .index
                        .into_iter()
                        .map(|(action, label, figure)| (action, label, figure, Glyph::Book)),
                )
                .build(),
        }
    }

    /// Draws a list, and keeps the page number inside it.
    pub(crate) fn rolled(&mut self, context: &mut Context, title: &str, roll: &Roll) -> Screen {
        let mut top = ScreenBuilder::new("plays-list")
            .top_bar(title)
            .owns_back(true);
        if let Some((level, words)) = &self.notice {
            top = top.banner(*level, words.as_str());
        }
        let page = self.list_page;
        let (mut on, mut pages) = (0, 1);
        let metrics = context.metrics();
        let printed = self
            .press
            .print(context, metrics, top.clone(), false, |face, m, room| {
                let (sheet, at, count) = bills::roll(face, m, room, roll, page);
                (on, pages) = (at, count);
                sheet
            });
        self.list_page = on;
        match printed {
            Some(screen) if pages > 1 => screen.page_turns("list-previous", "list-next").build(),
            Some(screen) => screen.build(),
            None => top
                .rows(roll.entries.iter().take(6).map(|entry| {
                    (
                        entry.action.clone(),
                        entry.title.clone(),
                        entry.under.clone(),
                        Glyph::Book,
                    )
                }))
                .build(),
        }
    }

    fn play_entry(&mut self, play: &'static Play) -> Entry {
        Entry {
            action: self.tap(format!("bill-{}", play.id), Tap::Bill(play.id.to_owned())),
            title: play.title.to_owned(),
            figure: format!("{} min", play.minutes()),
            under: format!("{} · {}", play.author, hall::company(play)),
        }
    }

    pub(crate) fn shelf(&mut self, context: &mut Context, kind: Shelf) -> Screen {
        self.taps.clear();
        let entries: Vec<_> = kind
            .plays()
            .into_iter()
            .map(|play| {
                let mut entry = self.play_entry(play);
                if matches!(kind, Shelf::Author(_)) {
                    entry.under = format!("{} · {}", hall::sort(play), hall::company(play));
                }
                entry
            })
            .collect();
        let roll = Roll {
            heading: plural(entries.len(), "play", "plays"),
            entries,
            ..Roll::default()
        };
        self.rolled(context, kind.title(), &roll)
    }

    pub(crate) fn mine(&mut self, context: &mut Context) -> Screen {
        self.taps.clear();
        let own: Vec<(String, String, String)> = self
            .saved
            .shelf
            .iter()
            .map(|own| (own.id.clone(), own.title.clone(), own.author.clone()))
            .collect();
        let mut entries: Vec<_> = own
            .into_iter()
            .enumerate()
            .map(|(number, (id, title, author))| Entry {
                action: self.tap(format!("own-{number}"), Tap::Bill(id)),
                title,
                figure: String::new(),
                under: if author.is_empty() {
                    "Sent from your computer".to_owned()
                } else {
                    format!("{author} · Sent from your computer")
                },
            })
            .collect();
        let kept: Vec<String> = self.saved.kept.clone();
        for id in kept
            .iter()
            .map(String::as_str)
            .chain(BUNDLED.iter().map(|play| play.id))
        {
            if let Some(play) = library::find(id) {
                let entry = self.play_entry(play);
                entries.push(entry);
            }
        }
        let roll = Roll {
            heading: "These open without Wi-Fi".to_owned(),
            entries,
            ..Roll::default()
        };
        self.rolled(context, "On the reader", &roll)
    }

    pub(crate) fn authors(&mut self, context: &mut Context) -> Screen {
        self.taps.clear();
        let entries = hall::authors()
            .into_iter()
            .enumerate()
            .map(|(number, (author, count))| Entry {
                action: self.tap(
                    format!("author-{number}"),
                    Tap::Shelf(Shelf::Author(author)),
                ),
                title: hall::indexed(author),
                figure: count.to_string(),
                under: String::new(),
            })
            .collect();
        let roll = Roll {
            entries,
            ..Roll::default()
        };
        self.rolled(context, "Authors", &roll)
    }

    fn choice(&mut self, line: Line, words: &[&str], chosen: usize) -> Control {
        let name = match line {
            Line::CompanySpan | Line::SceneSpan | Line::SpeechSpan => "length",
            Line::CompanyKind => "kind",
            Line::Two => "two",
            Line::Who => "who",
        };
        let words = words
            .iter()
            .enumerate()
            .map(|(number, word)| {
                let action = self.tap(format!("{name}-{number}"), Tap::Choose(line, number));
                (action, (*word).to_owned())
            })
            .collect();
        Control::Choice(words, chosen)
    }

    pub(crate) fn company(&mut self, context: &mut Context) -> Screen {
        self.taps.clear();
        let company = self.asked.company;
        for (name, tap) in [
            ("fewer-men", Tap::Men(false)),
            ("more-men", Tap::Men(true)),
            ("fewer-women", Tap::Women(false)),
            ("more-women", Tap::Women(true)),
        ] {
            self.tap(name, tap);
        }
        let controls = vec![
            Control::Count {
                label: "Men".to_owned(),
                value: company.men.to_string(),
                less: "fewer-men",
                more: "more-men",
            },
            Control::Count {
                label: "Women".to_owned(),
                value: company.women.to_string(),
                less: "fewer-women",
                more: "more-women",
            },
            self.choice(Line::CompanySpan, &hall::PLAY_SPANS, company.span.0),
            self.choice(Line::CompanyKind, &hall::COMPANY_KINDS, company.kind),
        ];
        let entries: Vec<_> = company
            .plays()
            .into_iter()
            .map(|play| self.play_entry(play))
            .collect();
        let roll = Roll {
            controls,
            heading: format!("{} you can cast", plural(entries.len(), "play", "plays")),
            entries,
            none: "Every play here needs more people than that, or is of another length or kind."
                .to_owned(),
            here: None,
        };
        self.rolled(context, "By company", &roll)
    }

    pub(crate) fn duets(&mut self, context: &mut Context) -> Screen {
        self.taps.clear();
        let of = self.asked.of.clone();
        let own = of.as_deref().filter(|id| library::find(id).is_none());
        let (controls, pieces) = if own.is_some() {
            (Vec::new(), self.own_pieces(true))
        } else {
            let (two, span) = (self.asked.two, self.asked.scene_span);
            let controls = vec![
                self.choice(Line::Two, &hall::TWO, two),
                self.choice(Line::SceneSpan, &hall::SCENE_SPANS, span.0),
            ];
            let pieces = hall::duets(two, span, of.as_deref())
                .into_iter()
                .map(|(play, scene)| scene_of(play, scene))
                .collect();
            (controls, self.kept_first(pieces))
        };
        let count = pieces.len();
        let entries = self.found(pieces, of.is_some());
        let roll = Roll {
            controls,
            heading: plural(count, "scene for two", "scenes for two"),
            entries,
            none: "No scene is both. Choose another length, or any two.".to_owned(),
            here: None,
        };
        self.rolled(context, "Scenes for two", &roll)
    }

    pub(crate) fn speeches(&mut self, context: &mut Context) -> Screen {
        self.taps.clear();
        let of = self.asked.of.clone();
        let own = of.as_deref().filter(|id| library::find(id).is_none());
        let (controls, pieces) = if own.is_some() {
            (Vec::new(), self.own_pieces(false))
        } else {
            let (who, span) = (self.asked.who, self.asked.speech_span);
            let controls = vec![
                self.choice(Line::Who, &hall::WHO, who),
                self.choice(Line::SpeechSpan, &hall::SPEECH_SPANS, span.0),
            ];
            let pieces = hall::speeches(who, span, of.as_deref())
                .into_iter()
                .map(|(play, speech)| speech_of(play, speech))
                .collect();
            (controls, self.kept_first(pieces))
        };
        let count = pieces.len();
        let entries = self.found(pieces, of.is_some());
        let roll = Roll {
            controls,
            heading: plural(count, "long speech", "long speeches"),
            entries,
            none: "No speech is both. Choose another length, or anybody.".to_owned(),
            here: None,
        };
        self.rolled(context, "Speeches", &roll)
    }

    /// What opens without Wi-Fi comes first, each half in its own order.
    fn kept_first(&self, mut pieces: Vec<Piece>) -> Vec<Piece> {
        let is_here = |id: &str| BUNDLED.iter().any(|play| play.id == id) || self.is_kept(id);
        pieces.sort_by_cached_key(|piece| !is_here(&piece.id));
        pieces
    }

    fn found(&mut self, pieces: Vec<Piece>, is_one_play: bool) -> Vec<Entry> {
        pieces
            .into_iter()
            .enumerate()
            .map(|(number, piece)| {
                let play = self.title_of(&piece.id);
                let mut under = vec![];
                if piece.names.len() == 1 {
                    under.push(piece.names[0].clone());
                }
                if !is_one_play {
                    under.push(play);
                }
                if !piece.place.is_empty() {
                    under.push(piece.place.clone());
                }
                Entry {
                    title: if piece.names.len() == 1 {
                        piece.opening.clone()
                    } else {
                        piece.names.join(" and ")
                    },
                    figure: format!("{} min", minutes(piece.words)),
                    under: under.join(" · "),
                    action: self.tap(format!("found-{number}"), Tap::Found(piece)),
                }
            })
            .collect()
    }

    /// The scenes for two or the speeches of the script that is open, found
    /// in it here and now.
    fn own_pieces(&self, for_two: bool) -> Vec<Piece> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let script = &open.script;
        let name = |part: u16| {
            script
                .parts
                .get(usize::from(part))
                .map_or_else(String::new, |part| part.name.clone())
        };
        if for_two {
            return finds::pairs(script)
                .into_iter()
                .map(|pair| Piece {
                    id: open.id.clone(),
                    start: pair.start,
                    end: pair.end,
                    names: pair.parts.map(name).to_vec(),
                    words: pair.words,
                    place: place_in(script, pair.start),
                    opening: String::new(),
                })
                .collect();
        }
        finds::long_speeches(script)
            .into_iter()
            .map(|speech| Piece {
                id: open.id.clone(),
                start: speech.start,
                end: speech.end,
                names: vec![name(speech.part)],
                words: speech.words,
                place: place_in(script, speech.start),
                opening: finds::opening(
                    script
                        .text()
                        .get(speech.start as usize..speech.end as usize)
                        .unwrap_or_default(),
                    60,
                ),
            })
            .collect()
    }

    fn subject(&self) -> Option<Subject> {
        let mine = self.saved.place(&self.subject).map(|place| &place.part);
        if let Some(play) = library::find(&self.subject) {
            let mut facts = vec![format!(
                "About {} minutes · {}",
                play.minutes(),
                hall::company(play)
            )];
            facts.push(format!("Project Gutenberg {}", play.file));
            return Some(Subject {
                title: play.title.to_owned(),
                author: play.author.to_owned(),
                sort: hall::sort(play),
                translator: if play.translator.is_empty() {
                    String::new()
                } else {
                    format!("translated by {}", play.translator)
                },
                roles: play
                    .persons
                    .iter()
                    .map(|person| Role {
                        action: String::new(),
                        name: person.name.to_owned(),
                        about: person.about.to_owned(),
                        speeches: person.speeches as usize,
                        is_mine: mine.is_some_and(|mine| mine == person.name),
                    })
                    .collect(),
                facts,
                has_scenes: !play.scenes.is_empty(),
                has_speeches: !play.speeches.is_empty(),
            });
        }
        let open = self.open.as_ref().filter(|open| open.id == self.subject)?;
        let script = &open.script;
        let words: u32 = script
            .pieces
            .iter()
            .filter(|piece| piece.kind == crate::script::Kind::Speech)
            .map(|piece| finds::spoken(script.words(piece)))
            .sum();
        Some(Subject {
            title: script.title.clone(),
            author: script.author.clone(),
            sort: String::new(),
            translator: if script.translator.is_empty() {
                String::new()
            } else {
                format!("translated by {}", script.translator)
            },
            roles: script
                .cast()
                .into_iter()
                .map(|part| {
                    let part = &script.parts[usize::from(part)];
                    Role {
                        action: String::new(),
                        name: part.name.clone(),
                        about: part.about.clone(),
                        speeches: part.speeches,
                        is_mine: mine.is_some_and(|mine| *mine == part.name),
                    }
                })
                .collect(),
            facts: vec![format!(
                "About {} · Sent from your computer",
                plural(minutes(words) as usize, "minute", "minutes")
            )],
            has_scenes: !finds::pairs(script).is_empty(),
            has_speeches: !finds::long_speeches(script).is_empty(),
        })
    }

    pub(crate) fn bill(&mut self, context: &mut Context) -> Screen {
        self.taps.clear();
        let mut top = ScreenBuilder::new("plays-bill")
            .top_bar("Title page")
            .owns_back(true);
        let Some(mut subject) = self.subject() else {
            return top.build();
        };
        for (number, role) in subject.roles.iter_mut().enumerate() {
            role.action = self.tap(format!("part-{number}"), Tap::Part(role.name.clone()));
        }
        self.tap("read", Tap::NoPart);
        self.tap("duets", Tap::Duets);
        self.tap("speeches", Tap::Speeches);
        let mut bar = vec![(
            "read",
            if self.saved.place(&self.subject).is_some() {
                "Go on reading"
            } else {
                "Read"
            },
        )];
        if subject.has_scenes {
            bar.push(("duets", "Scenes for two"));
        }
        if subject.has_speeches {
            bar.push(("speeches", "Speeches"));
        }
        top = match bar.as_slice() {
            [(action, label)] => top.bottom_action(*action, *label),
            _ => top.action_bar(bar),
        };
        let bill = Bill {
            title: subject.title,
            author: subject.author,
            sort: subject.sort,
            translator: subject.translator,
            kicker: if self.then_learn {
                "Whose lines?".to_owned()
            } else {
                "Tap a name to take the part".to_owned()
            },
            roles: subject.roles,
            facts: subject.facts,
        };
        let page = self.list_page;
        let mut pages = 1;
        let metrics = context.metrics();
        let printed = self
            .press
            .print(context, metrics, top.clone(), false, |face, m, room| {
                let (sheet, count) = bills::bill(face, m, room, &bill, page);
                pages = count;
                sheet
            });
        self.list_page = page.min(pages - 1);
        match printed {
            Some(screen) if pages > 1 => screen.page_turns("list-previous", "list-next").build(),
            Some(screen) => screen.build(),
            None => top.heading(bill.title).build(),
        }
    }

    /// The page of one scene or speech, with the ways to work on it.
    pub(crate) fn piece(&mut self, context: &mut Context) -> Screen {
        let Some(piece) = self.piece.clone() else {
            return ScreenBuilder::new("plays-piece").owns_back(true).build();
        };
        let is_scene = piece.names.len() > 1;
        let title = if is_scene { "Scene for two" } else { "Speech" };
        let mut bar = vec![("read-piece".to_owned(), "Read it".to_owned())];
        for (number, name) in piece.names.iter().enumerate() {
            bar.push((
                format!("learn-{number}"),
                if is_scene {
                    context.clamped_row(&format!("Learn {name}"), 1, false)
                } else {
                    "Learn it".to_owned()
                },
            ));
        }
        let top = ScreenBuilder::new("plays-piece")
            .top_bar(title)
            .owns_back(true)
            .action_bar(bar);
        let play = self.title_of(&piece.id);
        let author = library::find(&piece.id).map_or("", |play| play.author);
        let mut facts = vec![format!(
            "{} · {} words",
            plural(minutes(piece.words) as usize, "minute", "minutes"),
            bills::thousands(piece.words as usize)
        )];
        if !piece.place.is_empty() {
            facts.push(piece.place.clone());
        }
        let abouts: Vec<String> = library::find(&piece.id).map_or_else(Vec::new, |play| {
            piece
                .names
                .iter()
                .filter_map(|name| play.persons.iter().find(|person| person.name == *name))
                .filter(|person| !person.about.is_empty())
                .map(|person| format!("{}: {}", person.name, person.about))
                .collect()
        });
        let metrics = context.metrics();
        let printed = self
            .press
            .print(context, metrics, top.clone(), false, |face, m, room| {
                bills::piece(
                    face,
                    m,
                    room,
                    &bills::PieceBill {
                        play: &play,
                        author,
                        names: &piece.names,
                        opening: &piece.opening,
                        facts: &facts,
                        abouts: &abouts,
                    },
                )
            });
        printed.unwrap_or(top).build()
    }

    /// Answers a tap on a page of the theatre. False when it was not one.
    pub(crate) fn act_on_theatre(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.route == Route::Piece {
            return self.act_on_piece(context, action);
        }
        let Some(tap) = self.taps.get(&action).cloned() else {
            return false;
        };
        self.notice = None;
        match tap {
            Tap::Resume => {
                if let Some(id) = self.saved.last.clone() {
                    self.go(Route::Opening);
                    self.choose(context, &id, Wish::Resume);
                }
            }
            Tap::Bill(id) => {
                // The parts of a script the owner sent are only known once it
                // has been read.
                if library::find(&id).is_some() {
                    self.subject = id;
                    self.go(Route::Bill);
                } else {
                    self.go(Route::Opening);
                    self.choose(context, &id, Wish::Bill);
                }
            }
            Tap::Shelf(kind) => self.go(Route::Shelf(kind)),
            Tap::Company => self.go(Route::Company),
            Tap::Authors => self.go(Route::Authors),
            Tap::Mine => self.go(Route::Mine),
            Tap::Add => self.go(Route::Add),
            Tap::Duets | Tap::Speeches => {
                self.asked.of = (self.route == Route::Bill).then(|| self.subject.clone());
                self.go(if tap == Tap::Duets {
                    Route::Duets
                } else {
                    Route::Speeches
                });
            }
            Tap::Part(name) => {
                let id = self.subject.clone();
                self.choose(context, &id, Wish::Part(name));
            }
            Tap::NoPart => {
                let id = self.subject.clone();
                self.choose(context, &id, Wish::Resume);
            }
            Tap::Found(piece) => {
                self.piece = Some(piece);
                self.go(Route::Piece);
            }
            Tap::Choose(line, chosen) => {
                self.list_page = 0;
                match line {
                    Line::CompanySpan => self.asked.company.span = Span(chosen),
                    Line::CompanyKind => self.asked.company.kind = chosen,
                    Line::Two => self.asked.two = chosen,
                    Line::SceneSpan => self.asked.scene_span = Span(chosen),
                    Line::Who => self.asked.who = chosen,
                    Line::SpeechSpan => self.asked.speech_span = Span(chosen),
                }
                self.keep_company(context);
            }
            Tap::Men(more) => {
                self.list_page = 0;
                step(&mut self.asked.company.men, more);
                self.keep_company(context);
            }
            Tap::Women(more) => {
                self.list_page = 0;
                step(&mut self.asked.company.women, more);
                self.keep_company(context);
            }
        }
        true
    }

    fn keep_company(&mut self, context: &mut Context) {
        if self.saved.company != self.asked.company {
            self.saved.company = self.asked.company;
            self.save(context);
        }
    }

    fn act_on_piece(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(piece) = self.piece.clone() else {
            return false;
        };
        let part = (0..piece.names.len())
            .find(|number| action == action_id(&format!("learn-{number}")))
            .map(|number| piece.names[number].clone());
        if part.is_none() && action != action_id("read-piece") {
            return false;
        }
        self.choose(
            context,
            &piece.id,
            Wish::Piece {
                start: piece.start,
                end: piece.end,
                part,
            },
        );
        true
    }
}

fn step(count: &mut usize, more: bool) {
    *count = if more {
        (*count + 1).min(hall::MOST_ACTORS)
    } else {
        count.saturating_sub(1)
    };
}

pub(crate) fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", bills::thousands(count))
    }
}

fn scene_of(play: &Play, scene: usize) -> Piece {
    let scene = &play.scenes[scene];
    Piece {
        id: play.id.to_owned(),
        start: scene.start,
        end: scene.end,
        names: scene
            .who
            .iter()
            .filter_map(|who| play.persons.get(*who))
            .map(|person| person.name.to_owned())
            .collect(),
        words: scene.words,
        place: scene.place.to_owned(),
        opening: String::new(),
    }
}

fn speech_of(play: &Play, speech: usize) -> Piece {
    let speech = &play.speeches[speech];
    Piece {
        id: play.id.to_owned(),
        start: speech.start,
        end: speech.end,
        names: play
            .persons
            .get(speech.who)
            .map(|person| person.name.to_owned())
            .into_iter()
            .collect(),
        words: speech.words,
        place: speech.place.to_owned(),
        opening: speech.opening.to_owned(),
    }
}

fn place_in(script: &Script, at: u32) -> String {
    script
        .scenes
        .get(script.scene_at(script.piece_at(at)))
        .filter(|_| script.scenes.len() > 1)
        .map_or_else(String::new, |scene| scene.label.clone())
}
