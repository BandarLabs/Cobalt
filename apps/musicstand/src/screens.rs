//! What is on the panel: the library, what a search found, the setlists, how
//! to send music, and the stand itself.

use crate::library::{Item, Piece, Setlist, Tab, SAMPLE};
use crate::pages::by_halves;
use crate::{Asked, Asking, MusicStand, View};
use kobo_sdk::{BannerLevel, Chrome, Context, Glyph, Position, RowLead, Screen, ScreenBuilder};

pub const LIBRARY: &str = "library";
pub const SETLISTS: &str = "setlists";
pub const FIND: &str = "find";
pub const HELP: &str = "add-music";
pub const CHECK: &str = "check";
pub const NEW_LIST: &str = "new-list";
pub const DELETE_LIST: &str = "delete-list";
pub const ADD: &str = "add-pieces";
pub const DONE_ADDING: &str = "done-adding";
pub const LIST_PREVIOUS: &str = "list-previous";
pub const LIST_NEXT: &str = "list-next";
pub const MOVE_UP: &str = "move-up";
pub const MOVE_DOWN: &str = "move-down";
pub const TAKE_OUT: &str = "remove-entry";
pub const REMOVE: &str = "remove";
pub const YES: &str = "yes";
pub const NO: &str = "no";
pub const CLEAR: &str = "clear";
pub const PREVIOUS: &str = "previous";
pub const NEXT: &str = "next";
pub const MENU: &str = "menu";
pub const ZOOM: &str = "zoom";
pub const MARK: &str = "mark";
pub const LEAVE: &str = "leave";
pub const START: &str = "start-playing";

/// One line of a list.
struct Line {
    /// The action of a tap, which is also the start of the menu's name.
    name: String,
    title: String,
    detail: String,
    glyph: Glyph,
    menu: bool,
}

/// Puts the lines of one page under what is already on a screen, and says how
/// many pages there are and which lines are showing.
fn listed(
    context: &Context,
    screen: ScreenBuilder,
    lines: &[Line],
    page: usize,
) -> (ScreenBuilder, usize, Vec<usize>) {
    let titles: Vec<String> = lines
        .iter()
        .map(|line| {
            let title = kobo_sdk::drawable(&line.title);
            if line.menu {
                context.clamped_row_with_menu(&title, 2, true)
            } else {
                context.clamped_row(&title, 2, true)
            }
        })
        .collect();
    let details: Vec<String> = lines
        .iter()
        .map(|line| context.clamped_row(&kobo_sdk::drawable(&line.detail), 1, true))
        .collect();
    let labels: Vec<(&str, &str)> = titles
        .iter()
        .zip(&details)
        .map(|(title, detail)| (title.as_str(), detail.as_str()))
        .collect();
    let placed = screen.clone().build();
    let pages = context.paginate_rows_with_menu_under(&labels, true, Position::AtTheFoot, &placed);
    let count = pages.len().max(1);
    let page = page.min(count - 1);
    let shown = pages.get(page).cloned().unwrap_or_default();
    let mut screen = screen.rows_with_menu(shown.iter().map(|&at| {
        let line = &lines[at];
        let menu = if line.menu {
            format!("{}-menu", line.name)
        } else {
            String::new()
        };
        (
            line.name.clone(),
            titles[at].clone(),
            details[at].clone(),
            line.glyph,
            menu,
        )
    }));
    if count > 1 {
        screen = screen
            .page_turns(LIST_PREVIOUS, LIST_NEXT)
            .page_position(number(page + 1), number(count));
    }
    (screen, count, shown)
}

fn number(count: usize) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

/// The number in an action's name, such as `entry-12`.
pub fn numbered(name: &str, kind: &str) -> Option<u32> {
    name.strip_prefix(kind)?.parse::<u32>().ok()
}

/// `1 page`, `6 pages`.
fn counted(count: usize, one: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {one}{plural}")
}

/// The mark beside a piece, which with the line under its title is all that
/// tells a page of staves from a sheet of words.
const fn glyph(piece: &Piece) -> Glyph {
    match piece {
        Piece::Score(_) => Glyph::Note,
        Piece::Song(_) => Glyph::Music,
    }
}

impl MusicStand {
    fn bar(screen: ScreenBuilder, selected: usize) -> ScreenBuilder {
        screen.nav_bar(
            selected,
            [(LIBRARY, "Library"), (SETLISTS, "Setlists"), (FIND, "Find")],
        )
    }

    /// The banner over a list: what arrived, or what went wrong.
    fn noticed(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some(text) = self.keeping.trouble() {
            return screen.banner(BannerLevel::Error, text);
        }
        if let Some(title) = self.arrivals.busy_with() {
            let title: String = title.chars().take(60).collect();
            return screen.banner(
                BannerLevel::Info,
                kobo_sdk::drawable(&format!("Adding \u{201c}{title}\u{201d}.")),
            );
        }
        match &self.notice {
            Some((level, text)) => screen
                .banner(*level, kobo_sdk::drawable(text))
                .banner_action(CLEAR, "OK"),
            None => screen,
        }
    }

    /// The scores the last push could not make, in one banner. The computer
    /// has the full paths and reasons, and the pieces that did arrive need
    /// the room.
    fn not_imported(&self, context: &Context, screen: ScreenBuilder) -> ScreenBuilder {
        let message = match self.failures.as_slice() {
            [] => return screen,
            [failure] => {
                let file = failure.input.rsplit(['/', '\\']).next().unwrap_or_default();
                let message = format!("{file} did not import: {}", failure.reason);
                if context.clamped_row(&message, 3, true) == message {
                    message
                } else {
                    format!(
                        "Import failed for {}. Check your computer for details.",
                        context.one_line_row(file, true)
                    )
                }
            }
            many => format!(
                "{} files did not import. Check your computer for details.",
                many.len()
            ),
        };
        screen.banner(BannerLevel::Error, kobo_sdk::drawable(&message))
    }

    /// What a list says under a title: how long a score is, or who a song
    /// is by, and whether its corner is turned down.
    fn detail(&self, piece: &Piece) -> String {
        match piece {
            Piece::Score(id) => {
                let pages = match self.score(id).map_or(0, |score| score.pages) {
                    0 => "PDF".to_owned(),
                    count => counted(usize::try_from(count).unwrap_or(0), "page"),
                };
                let left = self.place.score(id);
                if left.marked {
                    format!("{pages} \u{b7} page {} marked", left.page + 1)
                } else {
                    pages
                }
            }
            Piece::Song(id) => {
                let artist = self
                    .library
                    .song(*id)
                    .map_or("", |song| song.artist.as_str());
                match (artist.is_empty(), self.place.song(*id).marked) {
                    (_, false) => artist.to_owned(),
                    (true, true) => "Marked".to_owned(),
                    (false, true) => format!("{artist} \u{b7} marked"),
                }
            }
        }
    }

    fn piece_lines(&self, query: Option<&str>) -> Vec<(Piece, Line)> {
        let wanted: Vec<String> = query
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.library
            .pieces()
            .into_iter()
            .filter(|piece| {
                let artist = match piece {
                    Piece::Score(_) => "",
                    Piece::Song(id) => self
                        .library
                        .song(*id)
                        .map_or("", |song| song.artist.as_str()),
                };
                let title = self.library.title(piece).unwrap_or_default();
                let text = format!("{title} {artist}").to_lowercase();
                wanted.iter().all(|word| text.contains(word))
            })
            .map(|piece| {
                let line = Line {
                    name: format!("open-{}", piece.key()),
                    title: self.library.title(&piece).unwrap_or_default().to_owned(),
                    detail: self.detail(&piece),
                    glyph: glyph(&piece),
                    // Scores are kept in step by the computer they came from,
                    // and taken off there.
                    menu: matches!(piece, Piece::Song(_)),
                };
                (piece, line)
            })
            .collect()
    }

    fn library_screen(&self, context: &Context) -> (ScreenBuilder, usize) {
        let mut screen = self
            .noticed(ScreenBuilder::new("music-library").top_bar("Music Stand"))
            .top_bar_action(HELP, "Add music");
        screen = self.not_imported(context, screen);
        let included = !self.library.has_own();
        let lines: Vec<Line> = self
            .piece_lines(None)
            .into_iter()
            .map(|(piece, line)| {
                if !included {
                    return line;
                }
                // Beside nothing of the owner's own, what matters about a
                // piece is whose it is and what plays it.
                let by = match &piece {
                    Piece::Score(id) => crate::included::by(id).unwrap_or_default(),
                    Piece::Song(_) => "Traditional \u{b7} words and chords",
                };
                Line {
                    glyph: Glyph::Music,
                    detail: by.to_owned(),
                    ..line
                }
            })
            .collect();
        if lines.is_empty() {
            screen = screen
                .splash(
                    Some(Glyph::Music),
                    "Your stand is empty",
                    "Scores and songs you send from your computer are listed here.",
                )
                .primary_button(CHECK, "Check for music");
            return (Self::bar(screen, 0), 1);
        }
        if included {
            screen = screen.section("Included");
        }
        let (screen, count, shown) = listed(context, screen, &lines, self.pages.library);
        let screen = self.piece_menu(screen, &lines, &shown);
        (Self::bar(screen, 0), count)
    }

    fn found_screen(&self, context: &Context) -> (ScreenBuilder, usize) {
        let query = self.query.as_deref().unwrap_or_default();
        let lines: Vec<Line> = self
            .piece_lines(Some(query))
            .into_iter()
            .map(|(_, line)| line)
            .collect();
        let mut screen = ScreenBuilder::new("music-found")
            .top_bar("Find")
            .top_bar_action(FIND, "Change")
            .heading_at_level(
                2,
                kobo_sdk::drawable(&format!("Music with \u{201c}{query}\u{201d}")),
            );
        if lines.is_empty() {
            screen = screen.text("No title or artist here has those words in it.");
            return (Self::bar(screen, 2), 1);
        }
        let (screen, count, shown) = listed(context, screen, &lines, self.pages.found);
        let screen = self.piece_menu(screen, &lines, &shown);
        (Self::bar(screen, 2), count)
    }

    /// The menu of a song, and the question before it is removed.
    fn piece_menu(&self, screen: ScreenBuilder, lines: &[Line], shown: &[usize]) -> ScreenBuilder {
        if let Some(Asking::RemoveSong(id)) = self.asking {
            let title = self
                .library
                .song(id)
                .map_or_else(String::new, |song| song.title.clone());
            let question = if id == SAMPLE {
                format!(
                    "\u{201c}{title}\u{201d} came with Music Stand and will not be listed again."
                )
            } else {
                format!("\u{201c}{title}\u{201d} is deleted from this reader. The file on your computer stays.")
            };
            return screen.confirm_loss(
                "Remove this song?",
                kobo_sdk::drawable(&question),
                (YES, "Remove"),
                (NO, "Keep"),
            );
        }
        let Some(name) = &self.menu else {
            return screen;
        };
        let visible = shown.iter().any(|&at| lines[at].name == *name);
        screen.row_overflow(
            format!("{name}-menu"),
            visible,
            [(REMOVE, "Remove", Glyph::Trash)],
        )
    }

    fn setlists_screen(&self, context: &Context) -> (ScreenBuilder, usize) {
        let mut screen = self
            .noticed(ScreenBuilder::new("music-setlists").top_bar("Setlists"))
            .top_bar_action(NEW_LIST, "New setlist");
        if self.library.setlists.is_empty() {
            screen = screen.splash(
                Some(Glyph::Music),
                "No setlists yet",
                "A setlist keeps music in playing order. The end of one piece turns to the start of the next.",
            );
            return (Self::bar(screen, 1), 1);
        }
        let lines: Vec<Line> = self
            .library
            .setlists
            .iter()
            .enumerate()
            .map(|(at, list)| Line {
                name: format!("list-{at}"),
                title: list.name.clone(),
                detail: self.contents(list),
                glyph: Glyph::Folder,
                menu: false,
            })
            .collect();
        let (screen, count, _) = listed(context, screen, &lines, self.pages.setlists);
        (Self::bar(screen, 1), count)
    }

    /// How many scores and songs a setlist has, and how many are not here.
    fn contents(&self, list: &Setlist) -> String {
        let (mut scores, mut songs, mut missing) = (0, 0, 0);
        for (_, item) in self.library.shown(list) {
            match item {
                Item::Piece(Piece::Score(_)) => scores += 1,
                Item::Piece(Piece::Song(_)) => songs += 1,
                Item::Wanted(_) => missing += 1,
            }
        }
        let mut parts = Vec::new();
        if scores > 0 {
            parts.push(counted(scores, "score"));
        }
        if songs > 0 {
            parts.push(counted(songs, "song"));
        }
        if missing > 0 {
            parts.push(format!("{missing} not here yet"));
        }
        if parts.is_empty() {
            "Empty".to_owned()
        } else {
            parts.join(", ")
        }
    }

    fn setlist_screen(&self, context: &Context, list: &Setlist) -> (ScreenBuilder, usize) {
        let mut screen = ScreenBuilder::new("music-setlist")
            .top_bar("Setlist")
            .top_bar_action(DELETE_LIST, "Delete");
        screen = self
            .noticed(screen)
            .heading_at_level(2, kobo_sdk::drawable(&list.name));
        let lines: Vec<Line> = self
            .library
            .shown(list)
            .enumerate()
            .map(|(row, (at, item))| self.setlist_line(row, at, item))
            .collect();
        let mut count = 1;
        if lines.is_empty() {
            screen = screen.splash(
                Some(Glyph::Music),
                "Nothing on this setlist yet",
                "Tap Add from library to choose what to play.",
            );
        } else {
            let (listed, pages, shown) = listed(context, screen, &lines, self.pages.setlist);
            screen = listed;
            count = pages;
            if let Some(name) = &self.menu {
                let at = lines.iter().position(|line| line.name == *name);
                let mut items = Vec::new();
                if at.is_some_and(|at| at > 0) {
                    items.push((MOVE_UP, "Move up", Glyph::Previous));
                }
                if at.is_some_and(|at| at + 1 < lines.len()) {
                    items.push((MOVE_DOWN, "Move down", Glyph::Next));
                }
                items.push((TAKE_OUT, "Remove from setlist", Glyph::Trash));
                let visible = at.is_some_and(|at| shown.contains(&at));
                screen = screen.row_overflow(format!("{name}-menu"), visible, items);
            }
        }
        screen = screen.bottom_action(ADD, "Add from library");
        if self.asking == Some(Asking::DeleteSetlist) {
            screen = screen.confirm_loss(
                "Delete this setlist?",
                kobo_sdk::drawable(&format!(
                    "\u{201c}{}\u{201d} is deleted. Its music stays in your library.",
                    list.name
                )),
                (YES, "Delete"),
                (NO, "Keep"),
            );
        }
        (screen, count)
    }

    fn setlist_line(&self, row: usize, at: usize, item: &Item) -> Line {
        let (title, detail, glyph) = match item {
            Item::Piece(piece) => (
                self.library.title(piece).unwrap_or_default(),
                self.detail(piece),
                glyph(piece),
            ),
            Item::Wanted(title) => (title.as_str(), "Not here yet".to_owned(), Glyph::Search),
        };
        Line {
            name: format!("entry-{at}"),
            title: format!("{}. {title}", row + 1),
            detail,
            glyph,
            menu: true,
        }
    }

    /// The whole library, each piece saying where on the open setlist it
    /// already is. A piece may be played twice in one evening, so choosing
    /// it again adds it again.
    fn picker_screen(&self, context: &Context, list: &Setlist) -> (ScreenBuilder, usize) {
        let mut screen = ScreenBuilder::new("music-picker")
            .top_bar("Add from library")
            .top_bar_action(FIND, "Find");
        screen = self
            .noticed(screen)
            .heading_at_level(2, kobo_sdk::drawable(&list.name));
        let mut pieces = self.piece_lines(self.query.as_deref());
        let text = match &self.query {
            Some(query) if pieces.is_empty() => {
                format!("No title or artist has \u{201c}{query}\u{201d} in it.")
            }
            Some(query) => format!("Music with \u{201c}{query}\u{201d}"),
            None => "Tap a piece to add it to the end of the setlist.".to_owned(),
        };
        screen = screen.secondary(kobo_sdk::drawable(&text));
        for (piece, line) in &mut pieces {
            line.name = format!("pick-{}", piece.key());
            line.menu = false;
            let places: Vec<String> = self
                .library
                .shown(list)
                .enumerate()
                .filter(|(_, (_, item))| matches!(item, Item::Piece(on) if on == piece))
                .map(|(row, _)| (row + 1).to_string())
                .collect();
            if places.is_empty() {
                line.glyph = Glyph::Plus;
            } else {
                line.glyph = Glyph::Check;
                line.detail = format!("On this setlist as number {}", places.join(" and "));
            }
        }
        let lines: Vec<Line> = pieces.into_iter().map(|(_, line)| line).collect();
        let (screen, count, _) = listed(context, screen, &lines, self.pages.picker);
        (screen.bottom_action(DONE_ADDING, "Done"), count)
    }

    /// How music gets here, as the three things to do on the computer.
    ///
    /// It used to be a command to type. Everybody who set Cobalt up has the
    /// window it can be done in, and the command is in its help for those who
    /// would rather. Where large text leaves no room, the first sentence goes.
    fn help_screen(context: &Context) -> ScreenBuilder {
        let with = |sentence: bool| {
            let mut screen = ScreenBuilder::new("music-add").top_bar("Add music");
            if sentence {
                screen = screen.text("Send it from your computer over Wi-Fi.");
            }
            screen
                .rows([
                    (
                        "step-1",
                        "Open Cobalt on your computer",
                        "Get it at bandarlabs.github.io/Cobalt",
                        RowLead::Number(1),
                    ),
                    (
                        "step-2",
                        "Click Music Stand",
                        "In the list under Reader Tools",
                        RowLead::Number(2),
                    ),
                    (
                        "step-3",
                        "Choose your sheet music and send it",
                        "PDFs, or pictures of the pages",
                        RowLead::Number(3),
                    ),
                ])
                .secondary("Only send music you have the right to use.")
                .fill()
                .primary_button(CHECK, "Check for music")
        };
        let fits = !with(true)
            .build()
            .diagnostics(&context.metrics(), &Chrome::measuring(true))
            .has_errors();
        with(fits)
    }

    /// The field for a search or for the name of a setlist.
    fn field_screen(&self, asked: Asked) -> ScreenBuilder {
        let screen = ScreenBuilder::new("music-field");
        match asked {
            Asked::SetlistName => {
                screen
                    .top_bar("New setlist")
                    .text_entry(&self.field, "Setlist name", "Create")
            }
            Asked::Search => {
                screen
                    .top_bar("Find")
                    .text_entry(&self.field, "Title or artist", "Find")
            }
        }
    }

    /// The page of a score, or what is keeping it off the stand.
    fn score_screen(&self, context: &Context, id: &str) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("music-stand");
        if let Some((level, said)) = &self.said {
            screen = screen.banner(*level, said);
        }
        let Some(score) = self.library.score(id) else {
            return screen
                .top_bar("Music Stand")
                .banner(BannerLevel::Error, "This score is no longer on the reader.")
                .button(LEAVE, self.way_back());
        };
        // A whole page brings its own margins and has the panel to itself.
        // Half a page is kept inside the side margins: with Staff width on,
        // its own are cropped off, and the staves would otherwise run into
        // the frame of the reader.
        let halves = by_halves(self.place.score(id).zoomed, &context.metrics());
        screen = match self.page.picture {
            Some(picture) if halves => screen.unframed_picture(picture, 500),
            Some(picture) => screen.full_bleed_picture(picture, 500),
            None if self.page.is_loading() => screen.activity("Opening the page", None),
            None => screen,
        };
        screen
            .top_bar(kobo_sdk::drawable(&score.title))
            .page_turns(PREVIOUS, NEXT)
            .reading_menu(MENU)
    }

    fn score_controls(&self, over: ScreenBuilder, context: &Context, id: &str) -> ScreenBuilder {
        let left = self.place.score(id);
        let halves = by_halves(left.zoomed, &context.metrics());
        let half = match (halves, left.bottom_half) {
            (false, _) => "",
            (true, false) => " \u{b7} top half",
            (true, true) => " \u{b7} bottom half",
        };
        let pages = self.score(id).map_or(0, |score| score.pages);
        over.facts([("Page", format!("{} of {pages}{half}", left.page + 1))])
            .toggle(
                ZOOM,
                "Staff width",
                if left.zoomed {
                    "Margins cropped, staves larger"
                } else if halves {
                    "Half a page with margins"
                } else {
                    "The whole page"
                },
                left.zoomed,
            )
    }

    /// Where leaving the stand leads: back to the setlist the piece was
    /// opened from, or to the library.
    const fn way_back(&self) -> &'static str {
        match self.place.open {
            Some((_, Some(_))) => "Setlist",
            _ => "Library",
        }
    }

    /// The piece on the stand. The page has the panel: no clock or title
    /// over the music. The title comes back with a touch at the top edge,
    /// and the middle of the page opens the panel of controls.
    fn stand_screen(&self, context: &Context, piece: &Piece) -> Screen {
        let mut screen = match (piece, &self.sheet) {
            (Piece::Score(id), _) => self.score_screen(context, id),
            (Piece::Song(_), Some(sheet)) => self.sheet_screen(context, sheet),
            (Piece::Song(_), None) => ScreenBuilder::new("song").top_bar("Music Stand"),
        };
        if self.panel {
            let title = self.library.title(piece).unwrap_or_default();
            let marked = self.place.marked(piece);
            screen = screen.modal(kobo_sdk::drawable(title), |over| {
                match piece {
                    Piece::Score(id) => self.score_controls(over, context, id),
                    Piece::Song(_) => self.sheet_controls(over, context),
                }
                .toggle(
                    MARK,
                    "Corner mark",
                    if marked {
                        "Marked in your library"
                    } else {
                        "Not marked"
                    },
                    marked,
                )
                .button(LEAVE, self.way_back())
            });
        } else if self.is_telling() {
            // Nothing on a page of music says that it can be tapped. This is
            // said over the first score anybody opens, and never again.
            let zoomed = matches!(piece, Piece::Score(id) if self.place.score(id).zoomed);
            let halves = by_halves(zoomed, &context.metrics());
            screen = screen.modal("Turning pages", |over| {
                let over = if halves {
                    over.text(
                        "Tap the right side for the next half page and the left side to go back.",
                    )
                } else {
                    over.text("Tap the right side to go on and the left side to go back.")
                        .text("The top half turns first, so you can play on from the bottom half.")
                };
                over.text("Tap the middle for the menu.")
                    .primary_button(START, "Start playing")
            });
        }
        screen
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
    }

    pub fn show(&self, context: &mut Context) {
        let screen = self.screen(context).0;
        context.set_screen(screen);
    }

    /// The current screen, and how many pages its list has.
    pub fn screen(&self, context: &Context) -> (Screen, usize) {
        if !self.ready() {
            let screen = ScreenBuilder::new("music-opening")
                .top_bar("Music Stand")
                .activity("Opening your music", None);
            return (screen.build(), 1);
        }
        if let (View::Stand, Some((piece, _))) = (self.view, &self.place.open) {
            let screen = self.stand_screen(context, piece);
            return (screen.with_own_back(true), 1);
        }
        if let Some(asked) = self.asked {
            return (self.field_screen(asked).build().with_own_back(true), 1);
        }
        let list = self
            .place
            .setlist
            .and_then(|at| self.library.setlists.get(at));
        let (screen, count) = match (self.view, list) {
            (View::Help, _) => (Self::help_screen(context), 1),
            (View::Found, _) => self.found_screen(context),
            (View::Setlist, Some(list)) => self.setlist_screen(context, list),
            (View::Picker, Some(list)) => self.picker_screen(context, list),
            (View::Setlists | View::Setlist | View::Picker, _) => self.setlists_screen(context),
            (View::Library | View::Stand, _) => self.library_screen(context),
        };
        let top = self.view == View::Library;
        (screen.build().with_own_back(!top), count)
    }

    /// The tab the open view belongs to.
    pub const fn home(&self) -> View {
        match self.place.tab {
            Tab::Library => View::Library,
            Tab::Setlists => View::Setlists,
        }
    }
}
