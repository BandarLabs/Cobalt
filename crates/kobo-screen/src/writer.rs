//! Writes a tree of pieces as the simple page it was before a browser drew
//! it: headings, paragraphs, lists, tables, links and pictures.
//!
//! The tree was made to be spoken, so it has the words in order and says what
//! is a heading and what is a list. What it has lost is everything that was
//! only space: two captions on two lines arrive as one run with nothing
//! between them. The frames still say where each run was drawn, and that is
//! how the space is put back.

use crate::piece::{count, letters, Flow, Kind, Piece, Rect, Role};
use std::collections::HashSet;
use std::fmt::Write as _;

/// The fewest letters a run has to be a sentence somebody reads and not a
/// label they glance at.
pub(crate) const SENTENCE: usize = 80;

/// A page put back together from what was read off the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    pub html: String,
    /// Letters of text, wherever they are.
    pub letters: usize,
    /// Letters in running paragraphs, which is what there is to read.
    pub prose: usize,
    /// How much there is in the best stretch of it: sentences count for a
    /// stretch, and labels, links and tables in among them count against it.
    /// A front page has as many sentences as a story and none of them long
    /// together.
    pub stretch: usize,
    /// Letters of labels and links that come before the first stretch worth
    /// the name. Under a shop's shelves there is small print as long as a
    /// story, and nobody is there for it.
    pub lead: usize,
    /// Letters inside links.
    pub linked: usize,
    /// Buttons, fields and other things to operate.
    pub controls: usize,
    /// Lines of verse, and the letters in them.
    pub verses: usize,
    pub versed: usize,
    pub headings: usize,
    pub pictures: usize,
    /// The largest share of the page's visible area a film takes.
    pub film: f64,
    /// The running paragraphs, for telling where in the page somebody has
    /// scrolled to from the words under a point.
    pub paragraphs: Vec<String>,
    /// How the paragraphs begin that show in the window, the first few.
    pub seen: Vec<String>,
}

impl Written {
    /// Whether another reading of a page says what this one did. A menu that
    /// marks where somebody is, or a button that lights up, changes the names
    /// a page gives its boxes and nothing that is read.
    #[must_use]
    pub fn says_what_is_in(&self, other: &Self) -> bool {
        self.html == other.html || unnamed(&self.html) == unnamed(&other.html)
    }
}

/// A page without the names of its boxes.
fn unnamed(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = [" id=\"", " class=\""]
        .iter()
        .filter_map(|name| rest.find(name).map(|at| (at, name.len())))
        .min()
    {
        let (start, length) = at;
        out.push_str(&rest[..start]);
        let after = &rest[start + length..];
        rest = after.find('"').map_or("", |end| &after[end + 1..]);
    }
    out.push_str(rest);
    out
}

/// Writes a page that has been cleared. `view` is the part of it that shows.
#[must_use]
pub fn write(page: &Piece, view: Rect) -> Written {
    let mut writer = Writer {
        view,
        address: without_place(&page.address),
        is_told: page.flow != Flow::Unsaid,
        ..Writer::default()
    };
    draw(page, &mut writer.drawn);
    let pieces = if page.children.is_empty() {
        std::slice::from_ref(page)
    } else {
        &page.children
    };
    let drawn = writer.drawn.clone();
    writer.blocks(pieces);
    // Scrolled down, a page shows how it parts its paragraphs only after the
    // ones that are out of sight above.
    if writer.unsure && writer.parted > writer.broken {
        let mut again = Writer {
            view,
            address: writer.address,
            is_told: writer.is_told,
            drawn,
            parted: writer.parted,
            broken: writer.broken,
            ..Writer::default()
        };
        again.blocks(pieces);
        writer = again;
    }
    writer.end_verse();
    writer.out
}

fn without_place(address: &str) -> &str {
    address.split('#').next().unwrap_or_default()
}

fn draw(piece: &Piece, drawn: &mut Vec<Rect>) {
    if matches!(piece.role, Role::Text | Role::Image | Role::Table)
        && piece.frame.width > 1.0
        && piece.frame.height > 1.0
    {
        drawn.push(piece.frame);
    }
    for child in &piece.children {
        draw(child, drawn);
    }
}

/// The last run of the paragraph being written.
#[derive(Clone, Copy)]
struct Before {
    frame: Rect,
    end: char,
    letters: usize,
    /// The left edge of the line it is in.
    start: f64,
    /// Whether a sentence ended with it.
    is_said: bool,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct Writer<'a> {
    out: Written,
    view: Rect,
    /// The page's own address, without the place in it.
    address: &'a str,
    /// Every run of words, picture and table that can be seen.
    drawn: Vec<Rect>,
    /// Whether the words being written are a raised or a lowered mark, which
    /// belongs to the word it is on wherever it is said to be.
    is_raised: bool,
    before: Option<Before>,
    /// Whether the page says where it ended a line, so that none has to be
    /// worked out from where the next one was drawn.
    is_told: bool,
    /// Lines the page itself ended since the last words were written.
    ended: usize,
    /// The box the lines being written are set across.
    column: Rect,
    /// How many times so far a line ended on purpose with an empty one after
    /// it, and with none.
    parted: usize,
    broken: usize,
    /// Empty lines written so far.
    gaps: usize,
    /// Two sentences may have an empty line between them, and nothing seen
    /// before them said whether this page has any.
    unsure: bool,
    /// Whether what is being written stands beside the page's own text: its
    /// menus, its foot, a box laid over it.
    is_aside: bool,
    /// Boxes the text runs beside, which shorten the lines next to them.
    beside: Vec<Rect>,
    /// The stretch of sentences being written: what it is worth so far, and
    /// how many letters of the page had been written when it last grew.
    running: (usize, usize),
    /// Short lines one under another, with no link in them, and their
    /// letters.
    verse: (usize, usize),
}

// MARK: Blocks

impl<'a> Writer<'a> {
    /// Writes pieces one under another, gathering the runs of text between
    /// the blocks into paragraphs.
    ///
    /// A box set beside the opening of a page comes before it in the tree, and
    /// read in that order an encyclopedia's page begins with its table of
    /// facts. It waits until the words beside it have been read.
    fn blocks(&mut self, pieces: &'a [Piece]) {
        let mut run: Vec<&'a Piece> = Vec::new();
        let mut aside: Vec<&'a Piece> = Vec::new();
        let mut index = 0;
        while index < pieces.len() {
            let set = lines(&pieces[index..]);
            if !set.is_empty() {
                self.paragraph(&run);
                run.clear();
                self.poem(set);
                index += set.len();
                continue;
            }
            let piece = &pieces[index];
            let rest = &pieces[index + 1..];
            index += 1;
            if self.is_inline(piece, run.last().copied(), rest.first()) {
                run.push(piece);
                continue;
            }
            self.paragraph(&run);
            run.clear();
            if piece.role == Role::Link && !piece.children.iter().any(holds_block) {
                self.paragraph(&[piece]);
                continue;
            }
            if !aside.is_empty() && begins(piece, &aside) {
                for waiting in std::mem::take(&mut aside) {
                    self.block(waiting);
                }
            }
            let floats = self.stands(piece, rest);
            if floats {
                self.beside.push(piece.frame);
            }
            if floats && self.out.paragraphs.is_empty() {
                aside.push(piece);
            } else {
                self.block(piece);
            }
        }
        self.paragraph(&run);
        for waiting in aside {
            self.block(waiting);
        }
    }

    /// Whether the words that come next are drawn beside a piece and not
    /// under it.
    ///
    /// Boxes stand one over another beside the same words, a picture and then
    /// a table of facts. What follows the picture is then the table, and the
    /// words come after that, some of them above the table and some beside
    /// it. Those are looked for further on, where they have to be more than
    /// the box holds: a column with a caption beside it is not the caption's
    /// box.
    fn stands(&self, piece: &Piece, next: &[Piece]) -> bool {
        let width = self.column.width;
        let is_narrow = |other: &Piece| width == 0.0 || other.frame.width <= width * 0.5;
        let frame = &piece.frame;
        // A column of sentences is what the page is, whatever is beside it.
        if frame.width <= 40.0
            || frame.height <= 80.0
            || !is_narrow(piece)
            || sentences(piece) >= 600
        {
            return false;
        }
        // Words that are scrolled out of sight have no place to be told by, so
        // a box right under one that stands beside them is taken to as well.
        if let Some(above) = self.beside.last() {
            if share_edge(frame, above) && (-4.0..=60.0).contains(&(frame.y - above.bottom())) {
                return true;
            }
        }
        let own = count(&piece.said());
        let mut is_nearest = true;
        for other in next.iter().take(6) {
            let Some(words) = first_words(other) else {
                continue;
            };
            if is_nearest && words.y < frame.bottom() - words.height && lies(&words, frame) {
                return true;
            }
            is_nearest = false;
            if count(&other.said()) > own.max(SENTENCE) && runs(other, frame) {
                return true;
            }
            let is_stacked = is_narrow(other) && share_edge(&other.frame, frame);
            if !is_stacked && other.frame.bottom() > frame.y {
                return false;
            }
        }
        false
    }

    fn block(&mut self, piece: &'a Piece) {
        let outer = std::mem::replace(&mut self.column, piece.frame);
        let was_aside = self.is_aside;
        self.is_aside |= is_beside(piece.kind);
        if let Some(tag) = landmark(piece.kind) {
            self.wrap(tag, piece, |writer| writer.blocks(&piece.children));
        } else {
            self.plain_block(piece);
        }
        self.is_aside = was_aside;
        self.column = outer;
    }

    fn plain_block(&mut self, piece: &'a Piece) {
        match piece.role {
            Role::Heading => {
                self.out.headings += 1;
                let linked = self.out.linked;
                self.wrap(heading_tag(piece.level), piece, |writer| {
                    writer.inlines(&piece.children, &piece.title);
                });
                // A headline that leads somewhere else is the end of whatever
                // was being told before it.
                if self.out.linked > linked {
                    self.running = (0, self.out.letters);
                }
            }
            Role::Image => self.picture(piece),
            Role::List => self.list(piece),
            Role::Table => self.table(piece),
            Role::TextArea if piece.children.is_empty() => {
                for line in piece.value.split('\n') {
                    self.text(line);
                }
            }
            Role::Quote => self.wrap("blockquote", piece, |writer| writer.blocks(&piece.children)),
            role if role.is_operated() => self.out.controls += 1,
            Role::Furniture | Role::Marker => {}
            _ => self.container(piece),
        }
    }

    fn container(&mut self, piece: &'a Piece) {
        if let Some((picture, caption)) = captioned(piece) {
            self.figure(piece, picture, &caption);
            return;
        }
        let fields = fields(piece);
        if fields > 0 {
            self.out.controls += fields;
            return;
        }
        let children = &piece.children;
        match piece.kind {
            Kind::Video | Kind::Audio => {
                if let Some(shows) = piece.frame.shared(&self.view) {
                    let share = shows.area() / self.view.area();
                    self.out.film = self.out.film.max(share);
                }
            }
            Kind::Math => self.formula(piece, true),
            Kind::Figure => self.wrap("figure", piece, |writer| writer.blocks(children)),
            Kind::Code | Kind::Listing => self.listing(piece),
            Kind::Quote => self.wrap("blockquote", piece, |writer| writer.blocks(children)),
            Kind::Term => self.wrap("dt", piece, |writer| writer.blocks(children)),
            Kind::Meaning => self.wrap("dd", piece, |writer| writer.blocks(children)),
            Kind::Terms => self.wrap("dl", piece, |writer| writer.blocks(children)),
            _ => {
                if let Some(heading) = heading_of(piece) {
                    self.block(heading);
                } else if piece.id.is_empty() && piece.class.is_empty() {
                    self.blocks(children);
                } else {
                    // A box with a name of its own keeps it: the names are how
                    // the article finder tells a menu from a story.
                    self.wrap("div", piece, |writer| writer.blocks(children));
                }
            }
        }
    }

    /// Lines kept as they were typed, broken where the screen broke them.
    fn listing(&mut self, piece: &Piece) {
        fn gather(piece: &Piece, has_ends: bool, last: &mut Option<Rect>, words: &mut String) {
            if piece.role == Role::Text {
                if !has_ends && last.is_some_and(|last| piece.frame.y > last.middle()) {
                    words.push('\n');
                }
                words.push_str(&piece.value);
                *last = Some(piece.frame);
            }
            for child in &piece.children {
                gather(child, has_ends, last, words);
            }
        }
        let mut words = String::new();
        // Code that has its line ends needs none put in. A site that sets
        // each line in a box of its own leaves them out.
        gather(piece, piece.said().contains('\n'), &mut None, &mut words);
        let words = words.trim_matches(['\n', '\r']);
        if words.is_empty() {
            return;
        }
        let letters = count(words);
        self.out.letters += letters;
        // Code between two paragraphs is part of what is being read, and says
        // nothing by itself: it neither adds to a stretch nor ends one.
        self.running.1 += letters;
        self.out.html.push_str("\n<pre>");
        escape(words, &mut self.out.html);
        self.out.html.push_str("</pre>");
    }

    fn list(&mut self, piece: &'a Piece) {
        let items: Vec<&Piece> = piece
            .children
            .iter()
            .filter(|item| !item.children.is_empty() || !item.value.is_empty())
            .collect();
        let is_numbered = items.iter().any(|item| {
            item.children
                .iter()
                .any(|part| part.role == Role::Marker && part.value.starts_with(char::is_numeric))
        });
        self.wrap(if is_numbered { "ol" } else { "ul" }, piece, |writer| {
            for item in items {
                if item.role == Role::List {
                    writer.list(item);
                    continue;
                }
                writer.wrap("li", item, |writer| {
                    let (letters, linked) = (writer.out.letters, writer.out.linked);
                    let paragraphs = writer.out.paragraphs.len();
                    writer.flow(inside(item));
                    // Its paragraphs, if it had any, have been weighed.
                    if writer.out.paragraphs.len() == paragraphs {
                        let letters = writer.out.letters - letters;
                        let linked = writer.out.linked - linked;
                        writer.weigh(&[item], letters, linked);
                    }
                });
            }
        });
    }

    fn table(&mut self, piece: &'a Piece) {
        let rows: Vec<&Piece> = piece
            .children
            .iter()
            .filter(|child| child.role == Role::Row)
            .collect();
        if rows.is_empty() {
            self.blocks(&piece.children);
            return;
        }
        self.wrap("table", piece, |writer| {
            let mut captions = HashSet::new();
            for (number, row) in rows.iter().enumerate() {
                if captions.contains(&number) {
                    continue;
                }
                if let Some(words) = rows.get(number + 1).and_then(|next| caption(next, row)) {
                    captions.insert(number + 1);
                    writer.wrap("tr", row, |writer| {
                        writer.out.html.push_str("<td><figure>");
                        writer.flow(&row.children[0].children);
                        writer.out.html.push_str("<figcaption>");
                        writer.inlines(words, "");
                        writer.out.html.push_str("</figcaption></figure></td>");
                    });
                    continue;
                }
                writer.wrap("tr", row, |writer| {
                    for cell in &row.children {
                        if cell.role == Role::Cell || !cell.children.is_empty() {
                            let tag = if cell.kind == Kind::Head { "th" } else { "td" };
                            writer.wrap(tag, cell, |writer| writer.flow(&cell.children));
                        }
                    }
                });
            }
        });
    }

    fn picture(&mut self, piece: &Piece) {
        if !piece.address.starts_with("http") && !piece.address.starts_with("data:image") {
            return;
        }
        self.out.pictures += 1;
        // Browsers put words of their own where a page left none.
        let is_asked = piece.label.starts_with("To get missing image descriptions")
            || piece.label.starts_with("Unlabel")
            || is_file_name(&piece.label);
        self.out.html.push_str("\n<img alt=\"");
        if !is_asked {
            escape(&piece.label, &mut self.out.html);
        }
        self.out.html.push_str("\" src=\"");
        escape(&piece.address, &mut self.out.html);
        self.out.html.push('"');
        // A picture further down the page has no size until it is scrolled
        // to, and one written as nothing by nothing is taken for a tracker.
        if piece.frame.width > 1.0 && piece.frame.height > 1.0 {
            let _ = write!(
                self.out.html,
                " width=\"{}\" height=\"{}\"",
                piece.frame.width.trunc(),
                piece.frame.height.trunc()
            );
        }
        self.names(piece);
        self.out.html.push('>');
    }

    fn figure(&mut self, piece: &'a Piece, picture: &Piece, caption: &[&'a Piece]) {
        self.wrap("figure", piece, |writer| {
            writer.picture(picture);
            writer.out.html.push_str("<figcaption>");
            for (number, part) in caption.iter().enumerate() {
                if number > 0 {
                    let has_ended = writer
                        .before
                        .is_some_and(|before| ".!?\u{2026}".contains(before.end));
                    writer.out.html.push_str(if has_ended { " " } else { ". " });
                }
                writer.before = None;
                writer.inline(part);
            }
            writer.before = None;
            writer.out.html.push_str("</figcaption>");
        });
    }

    // MARK: Formulas

    /// Writes a formula in the markup it was drawn from. The tree keeps what
    /// is over what and what is raised, which is all a formula is, and the
    /// reader sets it again in its own type.
    fn formula(&mut self, piece: &Piece, is_alone: bool) {
        let letters = piece.letters();
        if letters == 0 {
            return;
        }
        self.out.letters += letters;
        self.before = None;
        self.out.html.push_str(if is_alone {
            "\n<math display=\"block\">"
        } else {
            "<math>"
        });
        for child in &piece.children {
            markup(child, &mut self.out.html);
        }
        self.out.html.push_str("</math>");
    }

    // MARK: Runs of text

    /// Writes pieces inside something that is one line's worth, such as an
    /// item or a cell, keeping text as text and blocks as blocks.
    fn flow(&mut self, pieces: &'a [Piece]) {
        let first = pieces
            .iter()
            .position(|piece| piece.role != Role::Marker)
            .unwrap_or(pieces.len());
        let pieces = &pieces[first..];
        // A box holding only words, inside an item, is the item's words.
        if let [only] = pieces {
            if only.role == Role::Group && only.kind == Kind::Plain {
                self.flow(&only.children);
                return;
            }
        }
        if pieces.iter().all(|piece| self.is_inline(piece, None, None)) {
            self.inlines(pieces, "");
        } else {
            self.blocks(pieces);
        }
    }

    /// Writes lines set one under another as they were set, a verse to a
    /// paragraph.
    fn poem(&mut self, set: &'a [Piece]) {
        let lines = set.iter().filter(|line| line.says()).count();
        let is_verse = lines >= 8;
        if is_verse {
            self.out.verses += lines;
            self.out.versed += letters(set);
        }
        for verse in set
            .split(|line| !line.says())
            .filter(|verse| !verse.is_empty())
        {
            let from = self.out.letters;
            self.out.html.push_str("\n<p>");
            for (number, line) in verse.iter().enumerate() {
                if number > 0 {
                    self.out.html.push_str("<br>");
                }
                self.before = None;
                self.inline(line);
            }
            self.out.html.push_str("</p>");
            let verse: Vec<&Piece> = verse.iter().collect();
            if is_verse {
                self.end_verse();
                self.grow(self.out.letters - from);
                self.remember(&verse);
            } else {
                self.weigh(&verse, self.out.letters - from, 0);
            }
        }
        self.before = None;
    }

    fn paragraph(&mut self, run: &[&'a Piece]) {
        if run.is_empty() {
            return;
        }
        let from = self.out.html.len();
        let letters = self.out.letters;
        let linked = self.out.linked;
        self.out.html.push_str("\n<p>");
        self.before = None;
        self.ended = 0;
        // A run with empty lines in it is as many paragraphs as they make of
        // it, and each is counted and found by its own words.
        let mut parts = vec![(0, letters, linked)];
        for (number, piece) in run.iter().enumerate() {
            let known = (self.gaps, self.out.letters, self.out.linked);
            self.inline(piece);
            if self.gaps != known.0 {
                parts.push((number, known.1, known.2));
            }
        }
        let written = self.out.letters - letters;
        if !run.iter().any(|piece| piece.says()) || is_count(run, written) || is_marks(run, written)
        {
            self.out.letters = letters;
            if !self.out.html[from..].contains("<img") {
                self.out.html.truncate(from);
                return;
            }
        }
        self.out.html.push_str("</p>");
        if parts.len() == 1 {
            self.weigh(run, written, self.out.linked - linked);
            return;
        }
        parts.push((run.len(), self.out.letters.max(letters), self.out.linked));
        for pair in parts.windows(2) {
            let (part, next) = (pair[0], pair[1]);
            self.weigh(
                &run[part.0..next.0],
                next.1.saturating_sub(part.1),
                next.2 - part.2,
            );
        }
    }

    /// Counts a paragraph as prose when it is long enough to be a sentence
    /// and is not mostly links.
    fn weigh(&mut self, run: &[&Piece], letters: usize, linked: usize) {
        if letters < SENTENCE || linked * 2 >= letters {
            if linked == 0 && letters >= 12 {
                self.verse = (self.verse.0 + 1, self.verse.1 + letters);
            } else if letters > 0 {
                self.end_verse();
            }
            return;
        }
        self.end_verse();
        self.grow(letters);
        self.remember(run);
    }

    /// Keeps the words of a paragraph, by which a place in the page is found.
    fn remember(&mut self, run: &[&Piece]) {
        fn gather(piece: &Piece, words: &mut String) {
            if piece.role == Role::Text {
                words.push_str(&piece.value);
            }
            for child in &piece.children {
                gather(child, words);
            }
        }
        let mut words = String::new();
        for piece in run {
            gather(piece, &mut words);
        }
        let words = words.trim().to_owned();
        let frame = Rect::around(run.iter().map(|piece| &piece.frame)).unwrap_or_default();
        if !self.is_aside
            && self.out.seen.len() < 6
            && frame.height > 0.0
            && self.view.holds(frame.centre(), frame.y + 8.0)
        {
            self.out.seen.push(words.chars().take(50).collect());
        }
        self.out.paragraphs.push(words);
    }

    /// Counts sentences that have just been written, against everything else
    /// written since the last ones.
    fn grow(&mut self, letters: usize) {
        self.out.prose += letters;
        let between = self
            .out
            .letters
            .saturating_sub(letters)
            .saturating_sub(self.running.1);
        let worth = self.running.0.saturating_sub(between * 2) + letters;
        self.running = (worth, self.out.letters);
        if self.out.stretch < 600 && worth >= 600 {
            self.out.lead = self.out.letters.saturating_sub(self.out.prose);
        }
        self.out.stretch = self.out.stretch.max(worth);
    }

    /// Counts lines of verse as what they are. Not one of them is as long as a
    /// sentence, and eight together with no link in any are no menu.
    fn end_verse(&mut self) {
        let (lines, letters) = std::mem::take(&mut self.verse);
        if lines >= 8 && letters >= lines * 20 {
            self.grow(letters);
        }
    }

    fn text(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let letters = count(line);
        self.out.letters += letters;
        if letters >= SENTENCE {
            self.out.prose += letters;
            self.out.paragraphs.push(line.to_owned());
        }
        self.out.html.push_str("\n<p>");
        escape(line, &mut self.out.html);
        self.out.html.push_str("</p>");
    }

    fn inlines(&mut self, pieces: &'a [Piece], title: &str) {
        self.before = None;
        self.ended = 0;
        let letters = self.out.letters;
        for piece in pieces {
            self.inline(piece);
        }
        if self.out.letters == letters && !title.is_empty() {
            self.out.letters += count(title);
            escape(title, &mut self.out.html);
        }
    }

    fn inline(&mut self, piece: &'a Piece) {
        match piece.role {
            Role::Text => self.words(piece),
            Role::Link => {
                let letters = self.out.letters;
                let is_real = piece.address.starts_with("http");
                if is_real {
                    self.out.html.push_str("<a href=\"");
                    escape(&piece.address, &mut self.out.html);
                    self.out.html.push_str("\">");
                }
                for child in &piece.children {
                    self.inline(child);
                }
                if is_real {
                    self.out.html.push_str("</a>");
                }
                if !self.leads_here(piece) {
                    self.out.linked += self.out.letters - letters;
                }
            }
            Role::Image => self.picture(piece),
            role if role.is_operated() => self.out.controls += 1,
            Role::Group if piece.kind == Kind::Math => self.formula(piece, false),
            _ => {
                let tag = style(piece.kind);
                let outside = self.is_raised;
                self.is_raised |= matches!(piece.kind, Kind::Raised | Kind::Lowered);
                if let Some(tag) = tag {
                    let _ = write!(self.out.html, "<{tag}>");
                }
                for child in &piece.children {
                    self.inline(child);
                }
                if let Some(tag) = tag {
                    let _ = write!(self.out.html, "</{tag}>");
                }
                self.is_raised = outside;
            }
        }
    }

    /// Whether a link goes to a place in the page it is on: a note, or a
    /// heading that is a link to itself so that it can be copied.
    fn leads_here(&self, link: &Piece) -> bool {
        !self.address.is_empty()
            && link.address.contains('#')
            && without_place(&link.address) == self.address
    }

    /// Writes a run of words. A line end in one is where the page's own code
    /// ends a line, and nothing has to be worked out from where the next one
    /// was drawn.
    fn words(&mut self, piece: &Piece) {
        for (index, value) in piece.value.split('\n').enumerate() {
            self.ended += usize::from(index > 0);
            if self.ended == 0 || !value.trim().is_empty() {
                self.run(value, piece);
            }
        }
    }

    fn run(&mut self, value: &str, piece: &Piece) {
        let (Some(first), Some(last)) = (value.chars().next(), value.chars().next_back()) else {
            return;
        };
        let ended = std::mem::take(&mut self.ended);
        if let Some(before) = self.before.filter(|_| ended > 0) {
            if ended > 1 && before.letters > 0 {
                self.gaps += 1;
            }
            self.out
                .html
                .push_str(if ended > 1 { "<br><br>" } else { "<br>" });
        } else if let Some(before) = self.before {
            if self.needs_space(&before, first, &piece.frame) {
                self.out.html.push(' ');
            }
            let line = before.frame;
            if self.is_told {
                // Any line that was ended has a line end in its words.
            } else if self.column.width > 0.0
                && (before.is_said || (before.start - line.x).abs() < 1.0)
                && self.is_parted(&before, piece)
            {
                self.gaps += 1;
                self.out.html.push_str("<br><br>");
            } else if self.ends_short(&before, piece) {
                self.broken += 1;
                self.out.html.push_str("<br>");
            }
        }
        escape(value, &mut self.out.html);
        let letters = count(value);
        self.out.letters += letters;
        let left = piece.frame.x;
        let start = match self.before {
            Some(before) if piece.frame.y < before.frame.bottom() - 4.0 => before.start.min(left),
            _ => left,
        };
        // Whether a sentence ends here, inside whatever brackets or quotes.
        let is_said = value
            .chars()
            .rev()
            .find(|letter| !letter.is_whitespace() && !"\"\u{201d}\u{2019})]".contains(*letter))
            .map_or(value == "]", |letter| ".!?:\u{2026}".contains(letter));
        self.before = Some(Before {
            frame: piece.frame,
            end: last,
            letters,
            start,
            is_said,
        });
    }

    /// Whether two runs of words that have no space between them were drawn
    /// with one.
    fn needs_space(&self, before: &Before, first: char, next: &Rect) -> bool {
        if before.end.is_whitespace()
            || first.is_whitespace()
            || ")],.;:\u{2019}\u{201d}".contains(first)
            || "([\u{2018}\u{201c}".contains(before.end)
            || is_unspaced(first) && is_unspaced(before.end)
        {
            return false;
        }
        let last = &before.frame;
        // A page that says where its lines end has every space between two
        // words of one in its words, and what is left to look for is one made
        // by setting them apart.
        let is_below = !self.is_told && next.y > last.middle() && next.height > 0.0;
        let gap = next.x - last.right();
        // A small raised number stands a little off the word it is on, and
        // that is measured by the word and not by the number.
        let size = next.height.max(last.height);
        let is_small = next.height < last.height * 0.8 && first == '[';
        let is_mark = matches!(first, '[' | '\'') || self.is_raised;
        let is_back = !is_mark && !self.is_told && starts_back(next, last, before.letters);
        is_below || is_back || gap > size * 0.2 && !is_small
    }

    /// Whether an empty line stands between two runs of words, which is how an
    /// essay with no paragraphs in its code tells one from the next.
    ///
    /// Two lines of one paragraph are never a whole line apart, unless
    /// something on one of them is taller than the words are.
    fn is_parted(&mut self, before: &Before, next: &Piece) -> bool {
        let line = before.frame;
        if before.letters == 0 {
            return false;
        }
        if line.height <= 0.0 || next.frame.height <= 0.0 {
            if !before.is_said || !is_under_unseen(before, next) {
                return false;
            }
            if self.parted <= self.broken {
                self.unsure = true;
            }
            return self.parted > self.broken;
        }
        // What one line takes is known only of a run that is one line long. Of
        // a longer one it is worked out from how many letters fill its box.
        let filled = line.area() / (real(before.letters) * 0.42);
        let pitch = filled.sqrt().min(line.height).min(next.frame.height);
        if next.frame.y - line.bottom() <= pitch * 0.85 {
            return false;
        }
        let left = line.x.min(next.frame.x);
        let between = Rect::new(
            left,
            line.bottom() + 2.0,
            line.right().max(next.frame.right()) - left,
            next.frame.y - line.bottom() - 4.0,
        );
        if self
            .drawn
            .iter()
            .any(|box_| box_.shared(&between).is_some())
        {
            return false;
        }
        self.parted += 1;
        true
    }

    /// Whether a line was ended on purpose: the next one starts under it, and
    /// its first word would have fitted beside it. Paragraphs wrap only when
    /// they have to.
    fn ends_short(&self, before: &Before, next: &Piece) -> bool {
        let line = before.frame;
        if self.column.width <= 0.0
            || before.letters == 0
            || line.height <= 0.0
            || next.frame.height <= 0.0
            || next.frame.y < line.bottom() - line.height * 0.3
            // Two lines of one run share a box, and where the last of them
            // ended is not known.
            || line.height >= next.frame.height * 1.5
        {
            return false;
        }
        let first = next.value.split_whitespace().next().map_or(0, count);
        // How wide a letter is depends on which it is, so a few narrow ones at
        // the end of a line are no measure of the word that comes next.
        let is_one_line = next.frame.height < line.height * 1.5;
        let own = if is_one_line {
            next.frame.width / real(count(&next.value).max(1))
        } else {
            0.0
        };
        let letter = (line.width / real(before.letters))
            .max(line.height * 0.36)
            .max(own);
        let wanted = real(first + 3) * letter;
        // Most lines end where the box they are set in does, and there is no
        // more to ask.
        if self.column.width - (line.right() - before.start) <= wanted {
            return false;
        }
        let is_under = (next.frame.x - before.start).abs() < 2.0;
        self.room(&line, before.start, is_under) > wanted
    }

    /// How much more a line could have held. `is_under` says that the next
    /// line starts where this one does, as those of a centred verse do not.
    ///
    /// It ends at the first thing drawn to its right. The box a paragraph is
    /// set in goes on behind whatever it runs beside, a picture or a table of
    /// facts, and says nothing of it.
    fn room(&self, line: &Rect, start: f64, is_under: bool) -> f64 {
        let mut left = self.column.x;
        let mut right = self.column.right();
        for other in self.drawn.iter().chain(&self.beside) {
            if other.y >= line.bottom() - 3.0 || other.bottom() <= line.y + 3.0 {
                continue;
            }
            if other.x >= line.right() - 4.0 {
                right = right.min(other.x);
            } else if other.right() <= start + 4.0 {
                left = left.max(other.right());
            }
        }
        // Centred lines have as much free on their left as on their right. Any
        // other is set in from both edges by as much as it is from one.
        let before = (start - left).max(0.0);
        let after = (right - line.right()).max(0.0);
        let is_centred = !is_under && (before - after).abs() <= ((before + after) * 0.1).max(8.0);
        if is_centred {
            before + after
        } else {
            after - before
        }
    }

    /// Whether a piece is part of the line it is in rather than a thing of its
    /// own under it.
    #[allow(clippy::unused_self)]
    fn is_inline(&self, piece: &Piece, last: Option<&Piece>, next: Option<&Piece>) -> bool {
        match piece.role {
            Role::Text => true,
            Role::Link => piece.flow != Flow::Alone && !piece.children.iter().any(holds_block),
            // A picture no taller than the words beside it is one of them: a
            // flag, an icon, a formula drawn as a picture.
            Role::Image => last.is_some_and(|last| {
                last.role == Role::Text
                    && piece.frame.height > 0.0
                    && piece.frame.height <= last.frame.height * 2.0
            }),
            Role::Group => is_inline_box(piece, last, next),
            _ => false,
        }
    }

    // MARK: Writing

    fn wrap(&mut self, tag: &str, piece: &Piece, body: impl FnOnce(&mut Self)) {
        let _ = write!(self.out.html, "\n<{tag}");
        self.names(piece);
        self.out.html.push('>');
        body(self);
        let _ = write!(self.out.html, "</{tag}>");
    }

    fn names(&mut self, piece: &Piece) {
        for (name, value) in [("id", &piece.id), ("class", &piece.class)] {
            if !value.is_empty() {
                let _ = write!(self.out.html, " {name}=\"");
                escape(value, &mut self.out.html);
                self.out.html.push('"');
            }
        }
    }
}

// MARK: Telling pieces apart

/// Letters counted as a length to measure by. No page has enough of them for
/// the difference to show.
#[allow(clippy::cast_precision_loss)]
fn real(letters: usize) -> f64 {
    letters as f64
}

/// What an item says: the pieces in it, or the item itself when it is words.
fn inside(item: &Piece) -> &[Piece] {
    if item.children.is_empty() {
        std::slice::from_ref(item)
    } else {
        &item.children
    }
}

fn heading_tag(level: u8) -> &'static str {
    ["h1", "h1", "h2", "h3", "h4", "h5", "h6"][usize::from(level.min(6))]
}

/// A number alone on its line, which is a count of votes or of replies.
fn is_count(run: &[&Piece], written: usize) -> bool {
    let [line] = run else { return false };
    if written >= 8 {
        return false;
    }
    let line = line.said();
    line.contains(char::is_numeric)
        && line
            .chars()
            .all(|letter| letter.is_numeric() || "+-\u{2212},.kKmM".contains(letter))
}

/// The arrows, bars and brackets a thread is worked with, on a line of their
/// own. Stars or a dash between two parts of a story stay.
fn is_marks(run: &[&Piece], written: usize) -> bool {
    if written >= 12 {
        return false;
    }
    let said: String = run.iter().map(|piece| piece.said()).collect();
    said.contains(['|', '[', ']', '\u{25b2}', '\u{25bc}']) && !said.contains(char::is_alphanumeric)
}

fn share_edge(one: &Rect, other: &Rect) -> bool {
    (one.right() - other.right()).abs() < 4.0 || (one.x - other.x).abs() < 4.0
}

/// Whether words are level with a box and wholly to one side of it.
fn lies(words: &Rect, frame: &Rect) -> bool {
    words.y < frame.bottom()
        && words.bottom() > frame.y
        && (words.right() <= frame.x + 4.0 || words.x >= frame.right() - 4.0)
}

/// Whether any words in a piece are.
fn runs(piece: &Piece, frame: &Rect) -> bool {
    if piece.role == Role::Text {
        return piece.frame.height > 1.0 && lies(&piece.frame, frame);
    }
    piece.children.iter().any(|child| runs(child, frame))
}

/// Whether what is beside those boxes has come to its end: a heading opens the
/// next part of the page, and anything drawn lower is past them.
fn begins(piece: &Piece, aside: &[&Piece]) -> bool {
    let mut first = Some(piece);
    while let Some(look) = first.filter(|look| look.role == Role::Group) {
        first = look.children.first();
    }
    if first.is_some_and(|look| look.role == Role::Heading) {
        return true;
    }
    let end = aside
        .iter()
        .map(|waiting| waiting.frame.bottom())
        .fold(f64::NEG_INFINITY, f64::max);
    first_words(piece).is_some_and(|words| words.y >= end)
}

/// Letters in a piece that are in runs long enough to be sentences.
fn sentences(piece: &Piece) -> usize {
    if piece.role == Role::Text {
        return Some(count(&piece.value))
            .filter(|letters| *letters >= SENTENCE)
            .unwrap_or(0);
    }
    piece.children.iter().map(sentences).sum()
}

/// Where the first words in a piece are drawn.
fn first_words(piece: &Piece) -> Option<Rect> {
    if piece.role == Role::Text {
        return (piece.frame.height > 1.0 && !piece.value.is_empty()).then_some(piece.frame);
    }
    piece.children.iter().find_map(first_words)
}

/// How many boxes to type in a piece has, when they and what they are called
/// are all there is in it. The names say nothing without them.
fn fields(piece: &Piece) -> usize {
    fn look(piece: &Piece, fields: &mut usize, left: &mut usize) -> bool {
        match piece.role {
            Role::Field | Role::Combo => {
                *fields += 1;
                true
            }
            Role::Heading | Role::Image | Role::Table | Role::TextArea => false,
            _ => {
                let Some(less) = left.checked_sub(count(&piece.value)) else {
                    return false;
                };
                *left = less;
                piece.children.iter().all(|child| look(child, fields, left))
            }
        }
    }
    let mut fields = 0;
    if look(piece, &mut fields, &mut 60) {
        fields
    } else {
        0
    }
}

/// The heading of a box that holds one and nothing else but the small links
/// some pages put on its line, to edit the part under it or to copy its
/// address. They are tools of the page and no part of what it says.
fn heading_of(piece: &Piece) -> Option<&Piece> {
    let mut headings = piece
        .children
        .iter()
        .filter(|child| child.role == Role::Heading);
    let heading = headings.next()?;
    if headings.next().is_some() || piece.children.len() < 2 {
        return None;
    }
    piece
        .children
        .iter()
        .all(|other| {
            std::ptr::eq(other, heading)
                || matches!(other.role, Role::Link | Role::Button)
                    && other.frame.x >= heading.frame.right() - 2.0
                    && other.frame.y <= heading.frame.bottom()
                    && other.letters() <= 12
        })
        .then_some(heading)
}

/// The words of a row that are what the picture alone in the row over it is
/// called, as in a box of facts at the side of an article.
fn caption<'a>(row: &'a Piece, over: &Piece) -> Option<&'a [Piece]> {
    fn pictures(piece: &Piece) -> usize {
        usize::from(piece.role == Role::Image) + piece.children.iter().map(pictures).sum::<usize>()
    }
    let [cell] = row.children.as_slice() else {
        return None;
    };
    (over.children.len() == 1
        && pictures(over) == 1
        && over.letters() == 0
        && pictures(row) == 0
        && (3..160).contains(&row.letters())
        && cell.kind != Kind::Head
        && cell.children.iter().all(is_words))
    .then_some(&cell.children)
}

/// The picture and the words of a box that has one picture in it, and set
/// close against it a few words no wider than it is. Few sites say that those
/// are its caption, and on a page they look like nothing else.
///
/// A name printed over the picture says whose it is. It comes after what the
/// picture is of.
fn captioned(piece: &Piece) -> Option<(&Piece, Vec<&Piece>)> {
    fn sort<'a>(
        piece: &'a Piece,
        picture: &mut Option<&'a Piece>,
        words: &mut Vec<&'a Piece>,
    ) -> bool {
        if piece.role == Role::Image {
            return picture.replace(piece).is_none();
        }
        if is_words(piece) {
            if piece.says() {
                words.push(piece);
            }
            return true;
        }
        matches!(piece.role, Role::Group | Role::Link)
            && piece
                .children
                .iter()
                .all(|child| sort(child, picture, words))
    }
    if !matches!(piece.kind, Kind::Plain | Kind::Figure) || piece.children.is_empty() {
        return None;
    }
    let mut picture = None;
    let mut words = Vec::new();
    let is_sorted = piece
        .children
        .iter()
        .all(|child| sort(child, &mut picture, &mut words));
    let picture = picture.filter(|_| is_sorted)?;
    let frame = picture.frame;
    let letters: usize = words.iter().map(|word| word.letters()).sum();
    if frame.width < 90.0 || frame.height < 30.0 || !(3..500).contains(&letters) {
        return None;
    }
    let is_close = words
        .iter()
        .filter(|word| word.kind != Kind::Caption)
        .all(|word| word.frame.x > frame.x - 24.0 && word.frame.right() < frame.right() + 40.0);
    let is_under = |word: &Piece| word.frame.y > frame.bottom() - 4.0;
    let is_over = |word: &Piece| word.frame.bottom() < frame.y + 4.0;
    let gap = words
        .iter()
        .flat_map(|word| {
            [
                is_under(word).then(|| word.frame.y - frame.bottom()),
                is_over(word).then(|| frame.y - word.frame.bottom()),
            ]
        })
        .flatten()
        .fold(f64::INFINITY, f64::min);
    if !is_close || gap >= 28.0 {
        return None;
    }
    let mut caption: Vec<&Piece> = words.iter().copied().filter(|word| is_over(word)).collect();
    caption.extend(
        words
            .iter()
            .copied()
            .filter(|word| is_under(word) && !is_over(word)),
    );
    caption.extend(
        words
            .iter()
            .copied()
            .filter(|word| !is_under(word) && !is_over(word)),
    );
    Some((picture, caption))
}

/// Whether a box has nothing in it but a line or a few of words.
fn is_words(piece: &Piece) -> bool {
    match piece.role {
        Role::Text => true,
        Role::Link | Role::Group => piece.children.iter().all(is_words),
        _ => false,
    }
}

/// Whether a picture's description is only the end of its address, which is
/// what a browser says of one that was given none.
fn is_file_name(label: &str) -> bool {
    const ENDINGS: [&str; 7] = [".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".avif"];
    !label.contains(' ')
        && (label.starts_with('/')
            || label.contains('?')
            || ENDINGS
                .iter()
                .any(|ending| label.to_ascii_lowercase().ends_with(ending)))
}

fn markup(piece: &Piece, out: &mut String) {
    if piece.role == Role::Text {
        escape(&piece.value, out);
        return;
    }
    let parts = piece.children.len();
    // One part under another is known by where it is drawn, and by name where
    // nothing has been drawn yet.
    let is_raised = || match piece.label.as_str() {
        "raised" => true,
        "lowered" => false,
        _ => piece.children[1].frame.middle() < piece.children[0].frame.middle(),
    };
    let tag = match (piece.kind, parts) {
        (Kind::Fraction, 2) => "mfrac",
        (Kind::SquareRoot, _) => "msqrt",
        (Kind::Root, 2) => "mroot",
        (Kind::Scripts, 3) => "msubsup",
        (Kind::Scripts, 2) => ["msub", "msup"][usize::from(is_raised())],
        (Kind::UnderOver, 3) => "munderover",
        (Kind::UnderOver, 2) => ["munder", "mover"][usize::from(is_raised())],
        (Kind::MathTable, _) => "mtable",
        (Kind::MathRow, _) => "mtr",
        (Kind::MathCell, _) => "mtd",
        (Kind::MathText, _) => "mtext",
        (Kind::Identifier, _) => "mi",
        (Kind::Number, _) => "mn",
        (Kind::Operator, _) => "mo",
        (_, 1) => "",
        _ => "mrow",
    };
    if !tag.is_empty() {
        let _ = write!(out, "<{tag}>");
    }
    if piece.children.is_empty() {
        escape(&piece.value, out);
    }
    for child in &piece.children {
        markup(child, out);
    }
    if !tag.is_empty() {
        let _ = write!(out, "</{tag}>");
    }
}

/// The boxes at the start of `pieces` that are lines of one text and not
/// paragraphs of their own, with the empty ones that part its verses.
///
/// A poem on the web is often a box to each line, which to a browser is what a
/// paragraph is. Paragraphs have a space between them and lines have none. Out
/// of sight that cannot be told, and there an empty box among them says it:
/// nobody puts one where there is a space already.
fn lines(pieces: &[Piece]) -> &[Piece] {
    let Some(first) = pieces.first().filter(|first| is_line(first)) else {
        return &[];
    };
    let mut end = 0;
    let mut lines = 0;
    let mut gaps: Vec<f64> = Vec::new();
    let mut is_parted = false;
    for (length, piece) in pieces.iter().enumerate() {
        let is_gap = piece.role == Role::Group
            && !piece.says()
            && piece.letters() == 0
            && !holds_anything(piece);
        if !is_gap && (!is_line(piece) || piece.class != first.class) {
            break;
        }
        if !is_gap {
            if let Some(last) = length.checked_sub(1).map(|last| &pieces[last]) {
                let says = last.says();
                if says && last.frame.height > 1.0 && piece.frame.height > 1.0 {
                    gaps.push((piece.frame.y - last.frame.bottom()) / last.frame.height);
                }
                is_parted |= !says;
            }
            lines += 1;
            end = length + 1;
        }
    }
    let set = &pieces[..end];
    // The numbers along the side of a chart are set as close.
    if letters(set) < lines * 20 {
        return &[];
    }
    let is_tight = if gaps.is_empty() {
        is_parted && lines >= 8
    } else {
        gaps.iter().all(|gap| gap.abs() < 0.2)
    };
    if lines >= 4 && is_tight {
        set
    } else {
        &[]
    }
}

/// Whether a box holds one line of words, with nothing in it to press.
fn is_line(piece: &Piece) -> bool {
    fn is_plain(piece: &Piece) -> bool {
        piece.role == Role::Text
            || piece.role == Role::Group
                && (piece.kind == Kind::Plain || style(piece.kind).is_some())
                && piece.children.iter().all(is_plain)
    }
    piece.role == Role::Group
        && piece.kind == Kind::Plain
        && is_plain(piece)
        && piece.says()
        && piece.letters() <= 90
}

fn holds_anything(piece: &Piece) -> bool {
    piece
        .children
        .iter()
        .any(|child| !matches!(child.role, Role::Group | Role::Text) || holds_anything(child))
}

/// Whether words that are scrolled out of sight start a line of their own.
///
/// Out of sight they have no height, and all of them are said to be at the
/// edge of the window, so that a writer's name and what they do, set one over
/// the other, read as one word. How far along each starts is still told. One
/// that starts to the left of where the last ended is under it, unless the
/// last ran over several lines and this goes on from its end.
fn starts_back(next: &Rect, last: &Rect, letters: usize) -> bool {
    if next.height != 0.0 && last.height != 0.0 || last.width <= 1.0 || next.width <= 1.0 {
        return false;
    }
    let is_together = (next.x - last.x).abs() < 1.5;
    let is_on_one_line = letters < 40 && last.width > real(letters) * 4.5;
    is_together || is_on_one_line && next.x < last.right() - 4.0
}

/// Whether a sentence scrolled out of sight, which has no height, starts under
/// the one before it.
///
/// Two sentences with not even a space between them were parted by the end of
/// a line, for nobody writes them so. Whether an empty one followed is taken to
/// be as it is in the part of the page that can be seen.
fn is_under_unseen(before: &Before, next: &Piece) -> bool {
    let line = before.frame;
    let Some(first) = next.value.chars().next() else {
        return false;
    };
    if line.width <= 1.0 || next.frame.width <= 1.0 || before.end.is_whitespace() {
        return false;
    }
    let is_back = next.frame.x < line.right() - 4.0 || next.frame.x - line.x < 1.5;
    is_back && (first.is_uppercase() || first.is_numeric() || "\u{201c}\u{2018}\"".contains(first))
}

/// Whether a letter is of a script written without spaces.
fn is_unspaced(letter: char) -> bool {
    matches!(
        u32::from(letter),
        0x3001..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff
    )
}

fn is_inline_box(piece: &Piece, last: Option<&Piece>, next: Option<&Piece>) -> bool {
    // Code of more than one line keeps its lines.
    if piece.kind == Kind::Code && piece.said().contains('\n') {
        return false;
    }
    if style(piece.kind).is_some() {
        return true;
    }
    // Several lines of a derivation cannot be read at the height of one line
    // of words, wherever the page put them.
    if is_derivation(piece)
        // A formula with nothing beside it stands on a line of its own.
        || !matches!(piece.kind, Kind::Plain | Kind::Math)
        || piece.children.iter().any(holds_block)
    {
        return false;
    }
    match piece.flow {
        Flow::InLine => return true,
        Flow::Alone => return false,
        Flow::Unsaid => {}
    }
    // Words standing bare beside it have no box of their own, so they and it
    // are one paragraph, unless it is a box set under them.
    let after = next.filter(|next| next.role == Role::Text);
    if last.is_none() && after.is_none() {
        return false;
    }
    last.is_some_and(|last| goes_on(&last.frame, &piece.frame))
        || after.is_some_and(|after| goes_on(&piece.frame, &after.frame))
        || piece.kind == Kind::Plain && is_drawn_tight(piece)
}

/// Whether a formula is several long lines, and not a small matrix that belongs
/// in its sentence.
fn is_derivation(piece: &Piece) -> bool {
    fn rows(piece: &Piece) -> usize {
        if piece.kind == Kind::MathTable {
            piece.children.len()
        } else {
            piece.children.iter().map(rows).max().unwrap_or(0)
        }
    }
    piece.kind == Kind::Math && piece.frame.width > 200.0 && rows(piece) > 1
}

/// Whether one box begins on the line the other ended on.
fn goes_on(last: &Rect, next: &Rect) -> bool {
    // A page is not measured down to where nobody has scrolled yet. All that is
    // known there is how far along the line each thing is.
    if last.height < 1.0 || next.height < 1.0 {
        return (next.y - last.y).abs() < 1.0 && next.x >= last.right() - 2.0;
    }
    let wraps = next.height > last.height * 1.5;
    next.y < last.bottom() - 4.0 && next.bottom() > last.y && (wraps || next.x >= last.x - 1.0)
}

/// Whether a box is no larger than the words in it. A paragraph is as wide as
/// its column however short its words are, and a styled word that began a new
/// line is as wide as the word.
fn is_drawn_tight(piece: &Piece) -> bool {
    fn gather(piece: &Piece, drawn: &mut Option<Rect>) {
        if piece.role == Role::Text && piece.frame.height > 0.0 {
            *drawn = Some(drawn.map_or(piece.frame, |held| held.with(&piece.frame)));
        }
        for child in &piece.children {
            gather(child, drawn);
        }
    }
    let mut drawn = None;
    gather(piece, &mut drawn);
    drawn.is_some_and(|drawn| (drawn.width - piece.frame.width).abs() < 2.0)
}

fn holds_block(piece: &Piece) -> bool {
    match piece.role {
        Role::Heading | Role::List | Role::Table | Role::Page => true,
        Role::Image => piece.frame.height > 40.0,
        Role::Group if piece.kind == Kind::Figure => true,
        _ => piece.children.iter().any(holds_block),
    }
}

fn landmark(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Navigation | Kind::Search => "nav",
        Kind::Banner => "header",
        Kind::Foot => "footer",
        Kind::Beside => "aside",
        Kind::Main => "main",
        Kind::Article => "article",
        _ => return None,
    })
}

fn is_beside(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Navigation
            | Kind::Banner
            | Kind::Foot
            | Kind::Beside
            | Kind::Search
            | Kind::Dialog
            | Kind::Alert
            | Kind::Tip
    )
}

fn style(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Strong => "strong",
        Kind::Emphasis => "em",
        Kind::Code => "code",
        Kind::Raised => "sup",
        Kind::Lowered => "sub",
        Kind::Struck => "del",
        Kind::Inserted => "ins",
        _ => return None,
    })
}

/// Writes words as they are written in a page.
///
/// Some marks are left out: the one a page leaves where it put an object among
/// the words, and the hair of space some set before a bracket, which is a whole
/// space in a typeface without one.
pub(crate) fn escape(words: &str, out: &mut String) {
    let mut done = 0;
    for (at, byte) in words.bytes().enumerate() {
        let (instead, length) = match byte {
            b'&' => ("&amp;", 1),
            b'<' => ("&lt;", 1),
            b'>' => ("&gt;", 1),
            b'"' => ("&quot;", 1),
            0xe2 | 0xef if is_left_out(&words[at..]) => ("", 3),
            _ => continue,
        };
        out.push_str(&words[done..at]);
        out.push_str(instead);
        done = at + length;
    }
    out.push_str(&words[done..]);
}

fn is_left_out(words: &str) -> bool {
    words.starts_with(['\u{fffc}', '\u{200a}', '\u{200b}', '\u{2060}', '\u{feff}'])
}

pub(crate) fn escaped(words: &str) -> String {
    let mut out = String::new();
    escape(words, &mut out);
    out
}
