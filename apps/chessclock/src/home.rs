//! The first page, with the clocks to choose from.

use crate::face::Area;
use crate::grid::{self, Plate};
use crate::ink::Canvas;
use crate::keep::MOST_OWN;
use crate::presets::{self, Group};
use crate::screens::{link, millimetres, plate_name, room, unit, whole, GROUPS, SAVE_FAILED};
use crate::timing::Player;
use crate::ChessClock;
use kobo_sdk::{
    BannerLevel, Context, Glyph, PictureHandle, RowLead, Screen, ScreenBuilder, Space, TilePicture,
};
use kobo_ui::PictureLink;

const GRID: PictureHandle = PictureHandle::typeset(2);

/// The plates on the first page, drawn once and kept until they change.
pub struct Grid {
    plates: Vec<Plate>,
    chosen: Option<usize>,
    size: (i32, i32),
    canvas: Canvas,
    picture: TilePicture,
}

impl ChessClock {
    fn plates(&self) -> (Vec<Plate>, usize) {
        let mut plates: Vec<Plate> = self
            .clocks(self.settings.group)
            .iter()
            .map(|clock| Plate {
                numbers: presets::shorthand(&clock.control),
                name: kobo_sdk::drawable(&clock.name).into_owned(),
            })
            .collect();
        if self.settings.group == Group::Own && plates.len() < MOST_OWN {
            plates.push(Plate {
                numbers: String::new(),
                name: "New clock".to_owned(),
            });
        }
        let columns = if self.settings.group == Group::Go {
            2
        } else {
            3
        };
        (plates, columns)
    }

    fn home_with(
        &self,
        picture: Option<(TilePicture, u16)>,
        links: Vec<PictureLink>,
        words: Option<&str>,
        told: bool,
    ) -> Screen {
        let mut screen = ScreenBuilder::new("home")
            .top_bar("Chess Clock")
            .top_bar_glyph("games", "Games", Glyph::Clock)
            .top_bar_glyph("settings", "Settings", Glyph::Settings);
        if self.save_failed {
            screen = screen.banner(BannerLevel::Attention, SAVE_FAILED);
        }
        if self.removed_clock.is_some() {
            screen = screen
                .banner(BannerLevel::Info, "The clock is removed.")
                .banner_action("put-back", "Undo");
        }
        if let Some(record) = &self.record {
            let time = |player| presets::figures(record.game.left(player, 0).time);
            screen = screen.rows([(
                "go-on",
                "Go on with the game",
                if told {
                    format!(
                        "{} {}, {} {}",
                        kobo_sdk::drawable(record.name(Player::White)),
                        time(Player::White),
                        kobo_sdk::drawable(record.name(Player::Black)),
                        time(Player::Black)
                    )
                } else {
                    String::new()
                },
                RowLead::from(Glyph::Play),
            )]);
        }
        screen = screen.tabs(
            GROUPS
                .iter()
                .position(|(group, ..)| *group == self.settings.group)
                .unwrap_or(0),
            GROUPS.map(|(_, name, label)| (name, label)),
        );
        if let Some((picture, tall)) = picture {
            screen = screen
                .spacer(Space::Small)
                .unframed_picture(picture, tall)
                .picture_links(links)
                .spacer(Space::Small);
        }
        match words {
            Some(words) => if told { screen.text(words) } else { screen }
                .action_pair(("change", "Change"), ("set", "Set the clock")),
            None => screen.text("Make a clock from any time and any way of counting it."),
        }
        .build()
    }

    pub fn home_page(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let clocks = self.clocks(self.settings.group);
        let slot = Self::place_of(self.settings.group);
        let chosen = Some(self.settings.chosen[slot].min(clocks.len().saturating_sub(1)))
            .filter(|_| !clocks.is_empty());
        let words = chosen.map(|at| presets::words(&clocks[at].control));
        // The plates keep their places whichever is chosen, so the room is
        // measured under the longest description of all.
        let longest = clocks
            .iter()
            .map(|clock| presets::words(&clock.control))
            .max_by_key(String::len);
        let (plates, columns) = self.plates();
        let unit = unit(&metrics);
        let spread = |told| {
            let space = room(&metrics, |picture| {
                self.home_with(Some((picture, 1_000)), Vec::new(), longest.as_deref(), told)
            });
            (space, grid::places(plates.len(), columns, space, unit))
        };
        // Under large text and beside a game to go on with, the words would
        // leave plates too low for a finger. Then the words are left out.
        let roomy = |spots: &[Area]| {
            spots
                .iter()
                .all(|spot| spot.height >= metrics.touch_target_minimum())
        };
        let mut told = true;
        let (mut space, mut spots) = spread(told);
        if !roomy(&spots) {
            told = false;
            (space, spots) = spread(told);
        }
        let size = (space.0, grid::tall(&spots).min(space.1));
        let same = self.grid.as_ref().is_some_and(|kept| {
            kept.plates == plates && kept.chosen == chosen && kept.size == size
        });
        if !same {
            // Choosing another plate changes two of them, and the rest stand.
            let kept = self
                .grid
                .take()
                .filter(|kept| kept.plates == plates && kept.size == size);
            self.grid = self.tools.as_ref().and_then(|tools| {
                let was = kept.as_ref().map(|kept| kept.chosen);
                let mut canvas =
                    kept.map_or_else(|| Canvas::new(size.0, size.1, true), |kept| kept.canvas);
                grid::draw(tools, &mut canvas, &plates, &spots, chosen, unit, |at| {
                    was.is_none_or(|was| was == Some(at) || chosen == Some(at))
                });
                let picture = context.put_picture(
                    GRID,
                    whole(size.0),
                    whole(size.1),
                    canvas.pixels().to_vec(),
                )?;
                Some(Grid {
                    plates,
                    chosen,
                    size,
                    canvas,
                    picture,
                })
            });
        }
        let links = spots
            .iter()
            .enumerate()
            .map(|(at, area)| link(&plate_name(at), *area))
            .collect();
        let picture = self
            .grid
            .as_ref()
            .map(|kept| (kept.picture, millimetres(&metrics, size.1)));
        self.home_with(picture, links, words.as_deref(), told)
    }
}
