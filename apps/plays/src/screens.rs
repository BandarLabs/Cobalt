//! The screens of Plays.

use crate::bills::{Entry, Roll};
use crate::learn;
use crate::page::View;
use crate::rehearse::{self, Rehearsal, Shown};
use crate::theatre::plural;
use crate::{Memory, Plays, Route, Session};
use kobo_sdk::prelude::*;
use kobo_sdk::Glyph;
use kobo_ui::TextScale;

/// How much of the cue and of what leads up to it is asked for. The page
/// shows what it has room for.
const CUE: usize = 420;
const BEFORE: usize = 6;

impl Plays {
    pub(crate) fn screen(&mut self, context: &mut Context) -> Screen {
        if self.memory == Memory::Awaited {
            return ScreenBuilder::new("plays").top_bar("Plays").build();
        }
        match self.route {
            Route::Library => self.front(context),
            Route::Shelf(kind) => self.shelf(context, kind),
            Route::Company => self.company(context),
            Route::Authors => self.authors(context),
            Route::Mine => self.mine(context),
            Route::Duets => self.duets(context),
            Route::Speeches => self.speeches(context),
            Route::Piece => self.piece(context),
            Route::Bill => self.bill(context),
            Route::Add => self.add(),
            Route::Opening => self.opening(),
            Route::Script => self.script(),
            Route::Scenes => self.scenes(context),
            Route::Learn => self.learning(context),
        }
    }

    fn add(&self) -> Screen {
        let mut screen = ScreenBuilder::new("plays-add")
            .top_bar("Add a script")
            .owns_back(true);
        if let Some((level, words)) = &self.notice {
            screen = screen.banner(*level, words.as_str());
        }
        screen
            .text("On your computer, run this with the name of your file.")
            .command("kobo send FILE --to plays")
            .text(
                "The file can be plain text, Fountain or EPUB. Each speech has to begin with \
                 its speaker: HAMLET. on a line above it, or Hamlet: in front of it.",
            )
            .text("The play is under On the reader the next time you open Plays.")
            .build()
    }

    fn opening(&self) -> Screen {
        let screen = ScreenBuilder::new("plays-opening")
            .top_bar("Plays")
            .owns_back(true);
        if let Some(fetch) = &self.coming {
            if let Some(trouble) = &fetch.trouble {
                return screen.problem_state(trouble, "retry").build();
            }
            let label = format!("Fetching {} from Project Gutenberg", fetch.play.title);
            return screen.activity(label, Some(fetch.percent())).build();
        }
        let title = self
            .fetching
            .as_ref()
            .map_or_else(String::new, |(id, _)| self.title_of(id));
        screen.activity(format!("Opening {title}"), None).build()
    }

    /// The name of the scene a place is in, or of the play when it has no
    /// scenes to name.
    fn place_name(&self, at: u32) -> String {
        let Some(open) = &self.open else {
            return String::new();
        };
        let script = &open.script;
        script
            .scenes
            .get(script.scene_at(script.piece_at(at)))
            .filter(|_| script.scenes.len() > 1)
            .map_or_else(|| self.title_of(&open.id), |scene| scene.label.clone())
    }

    fn part_name(&self) -> Option<&str> {
        let part = self.part()?;
        let open = self.open.as_ref()?;
        open.script
            .parts
            .get(usize::from(part))
            .map(|part| part.name.as_str())
    }

    fn script(&self) -> Screen {
        let screen = ScreenBuilder::new("plays-script")
            .top_bar(self.place_name(self.at()))
            .top_bar_glyph("menu", "Options", Glyph::MoreVertical)
            .owns_back(true)
            .reading(true)
            .text_scale(self.scale())
            .page_turns("previous", "next")
            .reading_menu("menu");
        let screen = self.page.draw(screen);
        if self.asking {
            let title = self
                .open
                .as_ref()
                .map_or_else(String::new, |open| self.title_of(&open.id));
            let is_own = self.open.as_ref().is_some_and(|open| self.is_own(&open.id));
            let after = if is_own {
                "It is taken off the reader with your part and the lines marked to go over \
                 again. The file on your computer stays."
            } else {
                "It is taken off the reader with your part and the lines marked to go over \
                 again. It can be fetched again."
            };
            return screen
                .dialog(format!("Remove {title}?"), "keep", |panel| {
                    panel
                        .text(after)
                        .buttons([("keep", "Keep"), ("remove-now", "Remove")])
                })
                .build();
        }
        if !self.menu {
            return screen.build();
        }
        screen.popover("menu", |panel| self.menu(panel)).build()
    }

    fn menu(&self, panel: ScreenBuilder) -> ScreenBuilder {
        let panel = if self.part().is_some() {
            panel.segmented(
                usize::from(self.view() == View::Mine),
                [("whole", "Whole play"), ("mine", "My lines and cues")],
            )
        } else {
            panel
        };
        let scale = self.scale();
        let steps = TextScale::STEPS.len() - 1;
        let panel = panel
            .stepper(
                format!("Text size  {}%", scale.percent()),
                "smaller",
                Glyph::Minus,
                "larger",
                Glyph::Plus,
            )
            .stepper_ends(scale.smaller().is_some(), scale.larger().is_some())
            .stepper_track(u8::try_from(scale.step() * 100 / steps).unwrap_or(100));
        let mut row = vec![
            ("parts", "Part", Glyph::Person),
            ("scenes", "Scenes", Glyph::Book),
            ("learn", "Learn lines", Glyph::Chat),
        ];
        if self
            .open
            .as_ref()
            .is_some_and(|open| self.is_own(&open.id) || self.is_kept(&open.id))
        {
            row.push(("remove", "Remove", Glyph::Trash));
        }
        panel.controls(u8::try_from(row.len()).unwrap_or(4), row)
    }

    /// The acts and scenes, with how much there is in each for the part that
    /// has been taken.
    fn scenes(&mut self, context: &mut Context) -> Screen {
        let Some(open) = &self.open else {
            return ScreenBuilder::new("plays-scenes").build();
        };
        let script = &open.script;
        let part = self.part().zip(self.part_name());
        let here = script.scene_at(script.piece_at(self.at()));
        let entries = script
            .scenes
            .iter()
            .enumerate()
            .map(|(index, scene)| {
                let mut facts = Vec::new();
                let mut figure = String::new();
                if index == here {
                    facts.push("You are here".to_owned());
                }
                if let Some((part, name)) = part {
                    match script.speeches_in(scene, part) {
                        0 => facts.push(format!("{name} does not speak")),
                        count => figure = plural(count, "speech", "speeches"),
                    }
                }
                if !scene.place.is_empty() {
                    facts.push(scene.place.clone());
                }
                Entry {
                    action: format!("scene-{index}"),
                    title: scene.label.clone(),
                    figure,
                    under: facts.join(" · "),
                }
            })
            .collect();
        let roll = Roll {
            entries,
            here: Some(here),
            ..Roll::default()
        };
        self.rolled(context, "Acts and scenes", &roll)
    }

    fn learning(&mut self, context: &mut Context) -> Screen {
        let top = ScreenBuilder::new("plays-learn")
            .top_bar("Learn lines")
            .owns_back(true);
        let Some(session) = &self.session else {
            return top.build();
        };
        let Some(step) = self.step() else {
            return self.learned(session);
        };
        let Some(open) = &self.open else {
            return top.build();
        };
        let script = &open.script;
        let piece = &script.pieces[step.piece];
        let line = script
            .words(piece)
            .get((step.start - piece.start) as usize..(step.end - piece.start) as usize)
            .unwrap_or_default();
        let name = self.part_name().unwrap_or_default().to_owned();
        let rehearsal = Rehearsal {
            place: self.place_name(step.start),
            number: session.index + 1,
            count: session.steps.len(),
            name: &name,
            line,
            cue: learn::cue(script, &step, CUE),
            before: learn::before(script, &step, BEFORE),
            shown: session.shown,
            uncovered: &session.uncovered,
            is_marked: self
                .saved
                .place(&open.id)
                .is_some_and(|place| place.again.contains(&step.start)),
        };
        let top = match session.shown {
            Shown::All => top.action_bar([("again", "Go over again"), ("knew", "Knew it")]),
            Shown::Letters => top.bottom_action("show", "Show the line"),
            Shown::Covered => {
                top.action_bar([("letters", "First letters"), ("show", "Show the line")])
            }
        };
        let metrics = self.metrics(context);
        let printed = self
            .press
            .print(context, metrics, top.clone(), false, |face, _, room| {
                rehearse::draw(face, metrics, room, &rehearsal)
            });
        printed.unwrap_or(top).build()
    }

    /// The end of the lines that were being learned.
    fn learned(&self, session: &Session) -> Screen {
        let marked = self
            .open
            .as_ref()
            .and_then(|open| self.saved.place(&open.id))
            .map_or(0, |place| place.again.len());
        let label = session
            .scene
            .and_then(|scene| self.open.as_ref()?.script.scenes.get(scene))
            .map(|scene| scene.label.clone());
        let is_speech = self
            .piece
            .as_ref()
            .is_some_and(|piece| piece.names.len() == 1);
        let heading = match (label, session.range) {
            (Some(label), _) => format!("End of {label}"),
            (None, Some(_)) if is_speech => "End of the speech".to_owned(),
            (None, Some(_)) => "End of the scene".to_owned(),
            (None, None) => "End of the marked lines".to_owned(),
        };
        let mut screen = ScreenBuilder::new("plays-learned")
            .top_bar("Learn lines")
            .owns_back(true)
            .heading(heading)
            .facts([
                ("Lines in this round", session.steps.len().to_string()),
                ("Marked to go over again", marked.to_string()),
            ])
            .fill();
        let mut others = Vec::new();
        if marked > 0 {
            screen = screen.primary_button(
                "marked",
                format!("Go over {}", plural(marked, "marked line", "marked lines")),
            );
        }
        if session.scene.is_some() {
            if self.next_scene_start().is_some() {
                if marked > 0 {
                    others.push(("scene-next", "Next scene"));
                } else {
                    screen = screen.primary_button("scene-next", "Next scene");
                }
            }
            others.push(("scene-again", "This scene again"));
        } else if session.range.is_some() {
            others.push(("scene-again", "Once more"));
        }
        // The way out to the page is the Back at the top, as everywhere else.
        if !others.is_empty() {
            screen = screen.buttons(others);
        }
        screen.build()
    }
}
