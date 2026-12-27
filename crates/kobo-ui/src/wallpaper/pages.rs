//! Pages set from what an application left for the sleeping reader.
//!
//! Each is one printed page: a poem from an anthology, the front of a
//! newspaper, the chess corner. The words come from [`super::saved`] and every
//! decision about how they are set is made here, on the same 1000 × 1350 page
//! as the other desk scenes. Type is chosen by what fits, largest first, so a
//! short poem is set large and a long headline still ends.
use super::desk::{Align, Page, Rgb, INK, PAPER, TEAL};
use super::saved::{Article, Chess, Poem};
use super::scene::{put, text_width};
use crate::vector;
use crate::{Face, Glyph};

/// The margin the newspaper and the chess board share with the other scenes,
/// and the measure between the two margins.
const LEFT: i32 = 48;
const MEASURE: i32 = 904;

/// The dark squares, on a colour panel and on a grey one. The grey is a level
/// deeper than the board an application draws: this one is looked at from
/// across a room.
const DARK_BROWN: Rgb = [221, 187, 153];
const DARK_GREY: Rgb = [204; 3];

/// How wide `words` are in the reading face with capitals `size` units tall.
fn wide(p: &Page<'_>, words: &str, size: i32) -> i32 {
    text_width(words, Face::Reading, p.px(size).max(1))
}

/// `words` in rows no wider than `room`.
fn rows(p: &Page<'_>, words: &str, size: i32, room: i32) -> Vec<String> {
    let mut rows = vec![String::new()];
    for word in words.split_whitespace() {
        let last = rows.len() - 1;
        let next = format!("{} {word}", rows[last]);
        if rows[last].is_empty() {
            word.clone_into(&mut rows[last]);
        } else if wide(p, &next, size) <= p.px(room) {
            rows[last] = next;
        } else {
            rows.push(word.to_owned());
        }
    }
    rows
}

/// The largest setting of a title inside `room` by `height`, in at most
/// `most` rows. One too long even at the smallest size ends in an ellipsis.
fn title(
    p: &Page<'_>,
    words: &str,
    (room, height): (i32, i32),
    (largest, smallest): (i32, i32),
    most: usize,
) -> (i32, Vec<String>) {
    let most = |size: i32| {
        usize::try_from(height / leading(size))
            .unwrap_or(1)
            .clamp(1, most)
    };
    let mut size = largest;
    while size > smallest {
        let set = rows(p, words, size, room);
        if set.len() <= most(size) && set.iter().all(|row| wide(p, row, size) <= p.px(room)) {
            return (size, set);
        }
        size -= 2;
    }
    let mut set = rows(p, words, smallest, room);
    if set.len() > most(smallest) {
        set.truncate(most(smallest));
        if let Some(last) = set.last_mut() {
            last.push('…');
        }
    }
    (smallest, set)
}

/// From one row of a title to the next.
const fn leading(size: i32) -> i32 {
    size * 17 / 10
}

fn say(p: &mut Page<'_>, words: &str, (x, base): (i32, i32), size: i32) {
    p.typeset(
        words,
        (x, 1000 - x),
        base,
        (size, Face::Reading, INK),
        Align::Left,
    );
}

fn fact(p: &mut Page<'_>, words: &str, span: (i32, i32), base: i32, size: i32, align: Align) {
    p.typeset(words, span, base, (size, Face::Text, TEAL), align);
}

/// A poem's setting: the size of the verse, the title in its rows, and the
/// left edge the whole poem hangs from.
struct Setting {
    size: i32,
    title: Vec<String>,
    left: i32,
    top: i32,
}

/// Where the poem may stand: the measure, and the page above the poet's name.
const VERSE_ROOM: i32 = 850;
const VERSE_TOP: i32 = 100;
const VERSE_BOTTOM: i32 = 1155;

/// The largest size at which the whole poem is on the page with no line
/// broken, or nothing when there is none. Verses offers only poems that fit
/// at 24 and up; one step more is allowed for a panel that rounds unkindly.
fn setting(p: &Page<'_>, poem: &Poem) -> Option<Setting> {
    (23..=32).rev().find_map(|size| {
        let widest = poem
            .lines
            .iter()
            .map(|line| wide(p, line, size))
            .max()
            .unwrap_or(0);
        if widest > p.px(VERSE_ROOM) {
            return None;
        }
        let head = head(size);
        let title = rows(p, &poem.title, head, VERSE_ROOM);
        let longest = title.iter().map(|row| wide(p, row, head)).max()?;
        let height = i32::try_from(title.len()).ok()? * over(head)
            + poem.lines.iter().map(|line| step(line, size)).sum::<i32>();
        if title.len() > 3 || longest > p.px(VERSE_ROOM) || height > VERSE_BOTTOM - VERSE_TOP {
            return None;
        }
        // The longest line stands in the middle of the page and every other
        // line starts where it does. A long title may ask for more room, and
        // then the poem moves left with it rather than away from it.
        let units = |pixels: i32| pixels * 1000 / p.px(1000).max(1);
        let left = ((1000 - units(widest)) / 2)
            .min(925 - units(longest))
            .max(75);
        Some(Setting {
            size,
            title,
            left,
            // Above the middle, where the eye takes the middle to be.
            top: VERSE_TOP + (VERSE_BOTTOM - VERSE_TOP - height) * 2 / 5,
        })
    })
}

const fn head(size: i32) -> i32 {
    size * 3 / 2
}

const fn over(head: i32) -> i32 {
    head * 19 / 10
}

/// From one line of verse to the next. The space between stanzas is a little
/// less than a line, as an anthology sets it.
fn step(line: &str, size: i32) -> i32 {
    if line.is_empty() {
        size * 14 / 10
    } else {
        size * 2
    }
}

/// Sets a poem whole. Says false, with nothing drawn, for one that does not
/// fit: a poem cut in the middle is worse than no poem.
pub(super) fn poem(p: &mut Page<'_>, poem: &Poem) -> bool {
    let Some(set) = setting(p, poem) else {
        return false;
    };
    let head = head(set.size);
    let mut base = set.top + head;
    for row in &set.title {
        say(p, row, (set.left, base), head);
        base += over(head);
    }
    base += set.size * 3 / 2 - head + set.size;
    for line in &poem.lines {
        if !line.is_empty() {
            say(p, line, (set.left, base), set.size);
        }
        base += step(line, set.size);
    }
    say(p, &poem.poet, (set.left, 1236), 30);
    let span = (set.left, 1000 - LEFT - set.left);
    fact(p, &poem.source, span, 1290, 20, Align::Left);
    true
}

/// The gap between two columns, with a rule down the middle of it.
const GUTTER: i32 = 52;

/// The opening of an article, set in two columns.
struct Columns {
    size: i32,
    /// Each row and how far it is set in.
    rows: Vec<(String, i32)>,
}

const fn pitch(size: i32) -> i32 {
    size * 19 / 10
}

/// As much of `paragraphs` as fills two columns `height` tall, ending at the
/// end of a sentence, at whichever size leaves the least of the page empty.
/// Nothing when the first sentence alone is too long, or when the text is not
/// written in words with spaces between them.
fn columns(p: &Page<'_>, paragraphs: &[String], height: i32) -> Option<Columns> {
    let room = (MEASURE - GUTTER) / 2;
    let mut best: Option<(i32, Columns)> = None;
    for size in (22..=30).rev() {
        let most = usize::try_from(height / pitch(size) * 2).unwrap_or(0);
        let whole = sentences(p, paragraphs, (size, room), most)?;
        if whole.len() < 6 {
            continue;
        }
        let deep = i32::try_from(whole.len().div_ceil(2)).unwrap_or(0) * pitch(size);
        let empty = height - deep;
        if best.as_ref().is_none_or(|(least, _)| empty < *least) {
            best = Some((empty, Columns { size, rows: whole }));
        }
    }
    best.map(|(_, columns)| columns)
}

/// The rows of the longest opening that ends a sentence in `most` rows.
fn sentences(
    p: &Page<'_>,
    paragraphs: &[String],
    (size, room): (i32, i32),
    most: usize,
) -> Option<Vec<(String, i32)>> {
    let mut rows: Vec<(String, i32)> = Vec::new();
    let mut whole = Vec::new();
    for (n, paragraph) in paragraphs.iter().enumerate() {
        if rows.len() >= most {
            return Some(whole);
        }
        // The first paragraph starts full out, as a newspaper sets it.
        rows.push((String::new(), if n == 0 { 0 } else { size * 2 }));
        let mut words = paragraph.split_whitespace().peekable();
        while let Some(word) = words.next() {
            if wide(p, word, size) > p.px(room - size * 2) {
                return None;
            }
            let (row, indent) = rows.last_mut()?;
            let next = format!("{row} {word}");
            if row.is_empty() {
                word.clone_into(row);
            } else if wide(p, &next, size) <= p.px(room - *indent) {
                *row = next;
            } else {
                if rows.len() == most {
                    return Some(whole);
                }
                rows.push((word.to_owned(), 0));
            }
            if ends_sentence(word, words.peek().copied()) {
                whole.clone_from(&rows);
            }
        }
    }
    Some(whole)
}

/// Whether a sentence ends at `word`. A full stop after a title or an initial
/// does not end one, and neither does one the sentence carries on after.
fn ends_sentence(word: &str, next: Option<&str>) -> bool {
    let closing = |c: char| matches!(c, '"' | '\'' | '”' | '’' | ')' | ']');
    let opening = |c: char| matches!(c, '"' | '\'' | '“' | '‘' | '(' | '[');
    let word = word.trim_end_matches(closing).trim_start_matches(opening);
    let Some(stem) = word.strip_suffix(['.', '!', '?']) else {
        return false;
    };
    let short = matches!(
        stem,
        "Mr" | "Mrs" | "Ms" | "Dr" | "Prof" | "St" | "No" | "vs" | "etc" | "e.g" | "i.e"
    ) || (stem.chars().count() == 1 && stem.chars().all(char::is_uppercase));
    let resumes = next
        .and_then(|next| next.trim_start_matches(opening).chars().next())
        .is_some_and(char::is_lowercase);
    !(resumes || short && word.ends_with('.'))
}

/// Where an article is from, and how long it takes, which is left out when
/// the source does not say. The site gives way before the minutes do.
fn source(p: &mut Page<'_>, article: &Article, (x, room): (i32, i32), base: i32, size: i32) {
    if article.minutes == 0 {
        fact(p, &article.site, (x, room), base, size, Align::Left);
        return;
    }
    let minutes = format!("{} min", article.minutes);
    let set = |words: &str| text_width(words, Face::Text, p.px(size).max(1));
    let units = |pixels: i32| pixels * 1000 / p.px(1000).max(1);
    let taken = units(set(&minutes)) + 4;
    let named = (units(set(&article.site)) + 4).min(room - taken - 18);
    fact(p, &article.site, (x, named), base, size, Align::Left);
    let after = (named + 30).min(room - taken);
    fact(p, &minutes, (x + after, taken), base, size, Align::Left);
}

/// The front page of a newspaper made of the owner's own saved articles.
///
/// With the lead's opening kept on the reader it runs in two columns over
/// three more titles. Without it the headline stands alone, larger, over as
/// many as six.
pub(super) fn front(p: &mut Page<'_>, lead: &Article, others: &[Article], date: &str) {
    const RULE: i32 = 132;
    const FOOT: i32 = 1294;
    p.rect(LEFT, 60, MEASURE, 6, INK);
    say(p, date, (LEFT, 109), 24);
    p.rect(LEFT, RULE, MEASURE, 2, INK);

    let three = &others[..others.len().min(3)];
    let low = FOOT - if three.is_empty() { 0 } else { 236 };
    let (size, set) = title(p, &lead.title, (MEASURE, 360), (84, 44), 3);
    let rows = i32::try_from(set.len()).unwrap_or(1);
    let by = RULE + 48 + size + (rows - 1) * leading(size) + size * 4 / 10 + 46;
    let top = by + 26;
    if let Some(columns) = columns(p, &lead.paragraphs, low - top - 52) {
        headline(p, &set, RULE + 48 + size, size);
        source(p, lead, (LEFT, MEASURE), by, 22);
        p.rect(LEFT, top, MEASURE, 2, INK);
        body(p, &columns, top + 28);
        cells(p, three, (low, 236), three.len());
        return;
    }

    // Pairs, so no cell stands beside an empty one, except for a lone title,
    // which has the width of the page.
    let count = if others.len() == 1 {
        1
    } else {
        others.len() / 2 * 2
    };
    let across = count.min(2);
    let down = count.div_ceil(2);
    let low = FOOT - i32::try_from(down).unwrap_or(0) * 200;
    let (size, set) = title(p, &lead.title, (MEASURE, low - RULE - 170), (116, 44), 5);
    let rows = i32::try_from(set.len()).unwrap_or(1);
    let tall = rows * leading(size) + 20;
    let first = RULE + (low - RULE - tall) / 2 + size - 10;
    headline(p, &set, first, size);
    let by = first + (rows - 1) * leading(size) + size * 4 / 10 + 46;
    source(p, lead, (LEFT, MEASURE), by, 22);
    cells(p, &others[..count], (low, 200), across);
}

fn headline(p: &mut Page<'_>, set: &[String], mut base: i32, size: i32) {
    for row in set {
        say(p, row, (LEFT, base), size);
        base += leading(size);
    }
}

fn body(p: &mut Page<'_>, columns: &Columns, top: i32) {
    let room = (MEASURE - GUTTER) / 2;
    let half = columns.rows.len().div_ceil(2);
    let size = columns.size;
    for (column, rows) in columns.rows.chunks(half.max(1)).enumerate() {
        let x = LEFT + if column == 0 { 0 } else { room + GUTTER };
        let mut base = top + size;
        for (row, indent) in rows {
            say(p, row, (x + indent, base), size);
            base += pitch(size);
        }
    }
    let deep = i32::try_from(half).unwrap_or(1) - 1;
    p.rect(
        LEFT + room + GUTTER / 2,
        top,
        2,
        deep * pitch(size) + size + 6,
        INK,
    );
}

/// The other titles, `across` to a row from `low` down.
fn cells(p: &mut Page<'_>, articles: &[Article], (low, tall): (i32, i32), across: usize) {
    if articles.is_empty() {
        return;
    }
    let across = across.max(1);
    let columns = i32::try_from(across).unwrap_or(1);
    let room = (MEASURE - (columns - 1) * GUTTER) / columns;
    // Three narrow cells take more rows of a smaller headline than two.
    let (sizes, most) = if across == 3 {
        ((30, 23), 4)
    } else {
        ((36, 23), 2)
    };
    p.rect(LEFT, low, MEASURE, 4, INK);
    for (row, line) in articles.chunks(across).enumerate() {
        let y = low + i32::try_from(row).unwrap_or(0) * tall;
        if row > 0 {
            p.rect(LEFT, y, MEASURE, 2, INK);
        }
        for (column, article) in line.iter().enumerate() {
            let x = LEFT + i32::try_from(column).unwrap_or(0) * (room + GUTTER);
            if column > 0 {
                p.rect(x - GUTTER / 2, y + 26, 2, tall - 50, INK);
            }
            let (size, set) = title(p, &article.title, (room, tall - 90), sizes, most);
            let mut base = y + 30 + size;
            for words in &set {
                p.typeset(
                    words,
                    (x, room),
                    base,
                    (size, Face::Reading, INK),
                    Align::Left,
                );
                base += leading(size);
            }
            source(p, article, (x, room), y + tall - 24, 19);
        }
    }
}

fn man(letter: char) -> Option<Glyph> {
    Some(match letter {
        'K' => Glyph::ChessWhiteKing,
        'Q' => Glyph::ChessWhiteQueen,
        'R' => Glyph::ChessWhiteRook,
        'B' => Glyph::ChessWhiteBishop,
        'N' => Glyph::ChessWhiteKnight,
        'P' => Glyph::ChessWhitePawn,
        'k' => Glyph::ChessBlackKing,
        'q' => Glyph::ChessBlackQueen,
        'r' => Glyph::ChessBlackRook,
        'b' => Glyph::ChessBlackBishop,
        'n' => Glyph::ChessBlackKnight,
        'p' => Glyph::ChessBlackPawn,
        _ => return None,
    })
}

/// One chessman in a square of pixels: paper under a white one, ink, then the
/// cuts that keep a solid black one readable.
fn stand(p: &mut Page<'_>, glyph: Glyph, (left, top): (i32, i32), size: i32) {
    let black = vector::chess_side(glyph) == Some(true);
    let ground = vector::piece_ground(glyph).map(|shapes| (shapes, PAPER));
    let cuts = black.then(|| (vector::chess_inlay(glyph), PAPER));
    let ink = Some((vector::shapes(glyph), INK));
    for (shapes, colour) in [ground, ink, cuts].into_iter().flatten() {
        let drawn = vector::rendered(&shapes, size);
        for y in 0..size {
            for x in 0..size {
                let coverage = drawn.at(x, y);
                if coverage > 0 {
                    put(p.surface, left + x, top + y, colour, coverage);
                }
            }
        }
    }
}

/// The chess corner: the board from the side of whoever is to move, and the
/// answer to yesterday's under it.
pub(super) fn chess(p: &mut Page<'_>, chess: &Chess) {
    const TOP: i32 = 64;
    // Whole pixels to a square, so no square is a pixel wider than another.
    let square = p.px(MEASURE) / 8;
    let side = square * 8;
    let left = p.x0 + (p.px(1000) - side) / 2;
    let top = p.y0 + p.px(TOP);
    let edge = p.px(3).max(2);
    let block = |p: &mut Page<'_>, (x, y): (i32, i32), size: i32, colour: Rgb| {
        for down in y..y + size {
            for along in x..x + size {
                put(p.surface, along, down, colour, 255);
            }
        }
    };
    block(p, (left - edge, top - edge), side + edge * 2, INK);
    let dark = if p.surface.chroma.is_some() {
        DARK_BROWN
    } else {
        DARK_GREY
    };
    // A piece is drawn a tenth larger than its square: the artwork keeps a
    // margin of its own, and inside a square that margin is wasted.
    let piece = square * 11 / 10;
    let inset = (square - piece) / 2;
    for row in 0_usize..8 {
        for column in 0_usize..8 {
            let x = left + i32::try_from(column).unwrap_or(0) * square;
            let y = top + i32::try_from(row).unwrap_or(0) * square;
            let light = (row + column) % 2 == 0;
            block(p, (x, y), square, if light { PAPER } else { dark });
            let (rank, file) = if chess.black_to_move {
                (7 - row, 7 - column)
            } else {
                (row, column)
            };
            if let Some(glyph) = chess.board[rank][file].and_then(man) {
                stand(p, glyph, (x + inset, y + inset), piece);
            }
        }
    }
    let each = MEASURE / 8;
    for (n, letter) in ('a'..='h').enumerate() {
        let n = i32::try_from(n).unwrap_or(0);
        let place = if chess.black_to_move { 7 - n } else { n };
        fact(
            p,
            &letter.to_string(),
            (LEFT + place * each, each),
            TOP + MEASURE + 34,
            18,
            Align::Center,
        );
        fact(
            p,
            &(n + 1).to_string(),
            (4, 40),
            TOP + (7 - place) * each + each / 2 + 9,
            18,
            Align::Center,
        );
    }
    say(
        p,
        if chess.black_to_move {
            "Black to move"
        } else {
            "White to move"
        },
        (LEFT, 1094),
        46,
    );
    fact(p, &chess.title, (520, 432), 1094, 21, Align::Right);
    if let Some(answer) = &chess.yesterday {
        p.rect(LEFT, 1150, MEASURE, 2, INK);
        fact(
            p,
            "Yesterday’s answer",
            (LEFT, MEASURE),
            1196,
            20,
            Align::Left,
        );
        let (letters, set) = title(p, answer, (MEASURE, 100), (26, 18), 2);
        headline(p, &set, 1248, letters);
    }
}

#[cfg(test)]
mod tests {
    use super::super::saved::{sample, SavedPage};
    use super::super::{DeskData, SleepMoment, SleepScene};
    use super::*;
    use crate::Surface;

    const NOW: SleepMoment = SleepMoment {
        unix: 1_798_741_800,
        offset_minutes: 330,
    };

    fn drawn(scene: SleepScene, page: Option<SavedPage>, colour: bool) -> Vec<u8> {
        let data = DeskData {
            page,
            ..DeskData::default()
        };
        let mut panel = Surface::new(400, 540);
        scene.draw_with(&mut panel, colour, NOW, None, &data);
        panel.pixels
    }

    fn calendar() -> Vec<u8> {
        let mut panel = Surface::new(400, 540);
        SleepScene::MoonsPaper.draw(&mut panel, false, NOW, None);
        panel.pixels
    }

    #[test]
    fn a_poem_too_long_for_the_page_gives_way_to_the_calendar_and_is_never_cut() {
        let long = Poem {
            title: "A long poem".into(),
            lines: vec!["A line".into(); 60],
            ..Poem::default()
        };
        assert!(drawn(SleepScene::Poem, Some(SavedPage::Poem(long)), false) == calendar());
    }

    #[test]
    fn a_page_left_by_another_scene_is_not_shown() {
        let poem = sample(SleepScene::Poem);
        assert!(drawn(SleepScene::Chess, poem, false) == calendar());
    }

    #[test]
    fn the_board_is_turned_to_the_side_to_move_with_a_dark_square_near_the_left_hand() {
        let Some(SavedPage::Chess(mut board)) = sample(SleepScene::Chess) else {
            panic!("no sample position");
        };
        for colour in [false, true] {
            assert!(board.black_to_move);
            let black = drawn(
                SleepScene::Chess,
                Some(SavedPage::Chess(board.clone())),
                colour,
            );
            board.black_to_move = false;
            let white = drawn(
                SleepScene::Chess,
                Some(SavedPage::Chess(board.clone())),
                colour,
            );
            board.black_to_move = true;
            assert!(black != white);
            // The near left square is dark from either side.
            let square = 45;
            let (x, y) = (21, 26 + 7 * square + 3);
            for panel in [&black, &white] {
                assert!(panel[y * 400 + x] < 230);
            }
        }
    }

    #[test]
    fn a_sentence_ends_at_its_own_stop_and_not_at_a_title_or_an_initial() {
        assert!(ends_sentence("society.", Some("I")));
        assert!(ends_sentence("that.”", None));
        assert!(ends_sentence("way?", Some("“Yes")));
        assert!(!ends_sentence("Mr.", Some("Darcy")));
        assert!(!ends_sentence("W.", Some("B.")));
        assert!(!ends_sentence("out!”", Some("she")));
        assert!(!ends_sentence("and", Some("The")));
        assert!(!ends_sentence("3.5", Some("Metres")));
    }
}
