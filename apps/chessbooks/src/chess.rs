//! Positions, and moves as people write them down.
//!
//! The rules come from `shakmaty`. What is here is the part a game file needs
//! on top of them: the same move is written "Nf3", "Ng1-f3", "g1f3" or with a
//! figurine, castling is written with zeros as often as with the letter O, and
//! a printed diagram of a pawn formation has no kings on it at all.

use shakmaty::{
    fen::Fen, CastlingMode, CastlingSide, Chess, Color, Move, Position, PositionError, Role, Square,
};

pub const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// The men on the board as letters, White's in capitals, from a1 along the
/// first rank to h8. A space is an empty square.
pub type Men = [u8; 64];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Side {
    #[default]
    White,
    Black,
}

impl Side {
    pub const fn other(self) -> Self {
        match self {
            Self::White => Self::Black,
            Self::Black => Self::White,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Black => "Black",
        }
    }

    pub const fn is_black(self) -> bool {
        matches!(self, Self::Black)
    }
}

/// The position a game starts from.
#[derive(Clone, Debug)]
pub struct Setup {
    pub men: Men,
    pub turn: Side,
    /// The number of the first move.
    pub number: u32,
    /// Absent for a diagram nobody can move in, such as one without kings.
    pub position: Option<Chess>,
}

/// A move that was made.
#[derive(Clone, Debug)]
pub struct Played {
    pub position: Chess,
    pub san: String,
    /// Where it went from and to. A pass has neither.
    pub squares: Option<(u8, u8)>,
}

pub fn men_of(position: &Chess) -> Men {
    let mut men = [b' '; 64];
    for (slot, square) in men.iter_mut().zip(Square::ALL) {
        if let Some(piece) = position.board().piece_at(square) {
            let letter = if piece.color == Color::White {
                piece.role.upper_char()
            } else {
                piece.role.char()
            };
            *slot = u8::try_from(letter).unwrap_or(b' ');
        }
    }
    men
}

/// Reads a position as game files and books give it.
///
/// Wrong castling rights and en passant squares are common in files and do
/// not change what is on the board, so they are dropped rather than refused.
/// `None` means that the men themselves cannot be made out.
pub fn setup(fen: &str, shuffled: bool) -> Option<Setup> {
    let fen = fen.trim();
    let mut parts = fen.split_ascii_whitespace();
    let men = placement(parts.next()?)?;
    let turn = match parts.next() {
        Some("b" | "B") => Side::Black,
        _ => Side::White,
    };
    let number = fen
        .split_ascii_whitespace()
        .nth(5)
        .and_then(|number| number.parse::<u32>().ok())
        .filter(|number| (1..=9999).contains(number))
        .unwrap_or(1);
    let mode = if shuffled {
        CastlingMode::Chess960
    } else {
        CastlingMode::Standard
    };
    let position = Fen::from_ascii(fen.as_bytes()).ok().and_then(|fen| {
        fen.into_position::<Chess>(mode)
            .or_else(PositionError::ignore_invalid_castling_rights)
            .or_else(PositionError::ignore_invalid_ep_square)
            .or_else(PositionError::ignore_too_much_material)
            .or_else(PositionError::ignore_impossible_check)
            .ok()
    });
    Some(Setup {
        men,
        turn,
        number,
        position,
    })
}

/// The first field of a position on its own.
fn placement(text: &str) -> Option<Men> {
    let mut men = [b' '; 64];
    let mut rank = 7_usize;
    let mut file = 0_usize;
    for letter in text.bytes() {
        match letter {
            b'/' => {
                if file != 8 {
                    return None;
                }
                rank = rank.checked_sub(1)?;
                file = 0;
            }
            b'1'..=b'8' => file += usize::from(letter - b'0'),
            b'k' | b'q' | b'r' | b'b' | b'n' | b'p' | b'K' | b'Q' | b'R' | b'B' | b'N' | b'P' => {
                if file >= 8 {
                    return None;
                }
                men[rank * 8 + file] = letter;
                file += 1;
            }
            _ => return None,
        }
        if file > 8 {
            return None;
        }
    }
    (rank == 0 && file == 8 && men.iter().any(|man| *man != b' ')).then_some(men)
}

/// Plays a move written in any of the usual ways. `None` when it is not a
/// move, not legal here, or could be more than one move.
pub fn play(position: &Chess, written: &str) -> Option<Played> {
    let written = tidy(written);
    if matches!(written.as_str(), "--" | "Z0" | "null" | "pass" | "@@@@") {
        // Commentators pass a move to show a threat.
        return position.clone().swap_turn().ok().map(|position| Played {
            position,
            san: "--".to_owned(),
            squares: None,
        });
    }
    let movement = read(position, &written)?;
    after(position, &movement)
}

/// Plays the move between two squares, taking a queen for a pawn that gets
/// home unless `promotion` says otherwise.
pub fn play_squares(position: &Chess, from: u8, to: u8) -> Option<Played> {
    let movement = position
        .legal_moves()
        .into_iter()
        .filter(|movement| squares_of(movement) == Some((from, to)))
        .find(|movement| matches!(movement.promotion(), None | Some(Role::Queen)))?;
    after(position, &movement)
}

fn after(position: &Chess, movement: &Move) -> Option<Played> {
    let mut san = shakmaty::san::San::from_move(position, movement).to_string();
    let next = position.clone().play(movement).ok()?;
    if next.is_checkmate() {
        san.push('#');
    } else if next.is_check() {
        san.push('+');
    }
    Some(Played {
        position: next,
        san,
        squares: squares_of(movement),
    })
}

/// Where the moving man goes from and to. Castling is given as the king's own
/// two squares, which is what a player looks for on the board.
fn squares_of(movement: &Move) -> Option<(u8, u8)> {
    match movement {
        Move::Castle { king, rook } => {
            let (king, rook): (u8, u8) = ((*king).into(), (*rook).into());
            let file = if rook > king { 6 } else { 2 };
            Some((king, king / 8 * 8 + file))
        }
        Move::Put { .. } => None,
        other => Some((other.from()?.into(), other.to().into())),
    }
}

/// The squares the man on `from` can go to.
pub fn destinations(position: &Chess, from: u8) -> Vec<u8> {
    let mut squares = position
        .legal_moves()
        .iter()
        .filter_map(squares_of)
        .filter(|(start, _)| *start == from)
        .map(|(_, end)| end)
        .collect::<Vec<_>>();
    squares.sort_unstable();
    squares.dedup();
    squares
}

pub fn square_name(square: u8) -> String {
    let square = square.min(63);
    format!(
        "{}{}",
        char::from(b'a' + square % 8),
        char::from(b'1' + square / 8)
    )
}

/// The move without its praise, its check mark and its printer's habits.
fn tidy(written: &str) -> String {
    let mut text = String::with_capacity(written.len());
    for letter in written.chars() {
        match letter {
            '\u{2654}' | '\u{265a}' => text.push('K'),
            '\u{2655}' | '\u{265b}' => text.push('Q'),
            '\u{2656}' | '\u{265c}' => text.push('R'),
            '\u{2657}' | '\u{265d}' => text.push('B'),
            '\u{2658}' | '\u{265e}' => text.push('N'),
            '\u{2010}'..='\u{2015}' => text.push('-'),
            '\u{d7}' | ':' => text.push('x'),
            // A pawn is not named, and a sign after the move is a remark.
            '\u{2659}' | '\u{265f}' | '!' | '?' | '+' | '#' | '\u{2020}' | '\u{2021}' => {}
            other => text.push(other),
        }
    }
    for ending in ["e.p.", "e.p", "ep"] {
        if let Some(shorter) = text.strip_suffix(ending) {
            text.truncate(shorter.len());
            break;
        }
    }
    text
}

fn castles(written: &str) -> Option<CastlingSide> {
    let plain = written
        .chars()
        .filter(|letter| *letter != '-')
        .collect::<String>();
    let long = match plain.as_str() {
        "OO" | "00" | "oo" => false,
        "OOO" | "000" | "ooo" => true,
        _ => return None,
    };
    Some(if long {
        CastlingSide::QueenSide
    } else {
        CastlingSide::KingSide
    })
}

/// Finds the one legal move a tidied text can mean.
fn read(position: &Chess, written: &str) -> Option<Move> {
    if let Some(side) = castles(written) {
        return position.castling_moves(side).first().cloned();
    }
    let mut rest = written.as_bytes();
    let mut role = None;
    if let Some((letter, after)) = rest.split_first() {
        if letter.is_ascii_uppercase() {
            role = Some(Role::from_char(char::from(*letter))?);
            rest = after;
        }
    }
    let mut squares = Vec::with_capacity(4);
    let mut promotion = None;
    for &letter in rest {
        match letter {
            b'x' | b'-' | b'=' | b'/' | b'(' | b')' => {}
            _ if promotion.is_some() => return None,
            b'a'..=b'h' | b'1'..=b'8' if squares.len() < 4 && !finished(&squares, letter) => {
                squares.push(letter);
            }
            b'Q' | b'R' | b'B' | b'N' | b'q' | b'r' | b'b' | b'n' if squares.len() >= 2 => {
                promotion = Role::from_char(char::from(letter));
            }
            _ => return None,
        }
    }
    let split = squares.len().checked_sub(2)?;
    let (start, end) = squares.split_at(split);
    let to = Square::from_ascii(end).ok()?;
    let start_file = start.iter().find(|letter| letter.is_ascii_lowercase());
    let start_rank = start.iter().find(|letter| letter.is_ascii_digit());
    if role.is_none() && start.len() < 2 {
        role = Some(Role::Pawn);
    }
    let candidates = match role {
        Some(role) => position.san_candidates(role, to),
        // Two whole squares and no letter, as a computer writes it.
        None => position.legal_moves(),
    };
    let mut found = None;
    for movement in candidates {
        let (from, end) = match movement {
            Move::Normal { from, to, .. } | Move::EnPassant { from, to } => (from, to),
            Move::Castle { king, rook } if role.is_none() => {
                let landing = squares_of(&movement).map(|(_, end)| end);
                if rook == to {
                    (king, rook)
                } else if landing == Some(u8::from(to)) {
                    (king, to)
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        let name = square_name(u8::from(from));
        let name = name.as_bytes();
        if end != to
            || start_file.is_some_and(|file| *file != name[0])
            || start_rank.is_some_and(|rank| *rank != name[1])
        {
            continue;
        }
        let becomes = movement.promotion();
        // A pawn that gets home without a letter becomes a queen.
        if becomes.is_some() && becomes != promotion.or(Some(Role::Queen))
            || becomes.is_none() && promotion.is_some()
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(movement);
    }
    found
}

/// Whether `letter` cannot belong to the squares read so far, which is how the
/// bishop of "axb8b" is told from the file of the same name.
fn finished(squares: &[u8], letter: u8) -> bool {
    letter == b'b' && squares.len() == 3 && matches!(squares.last(), Some(b'1' | b'8'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(fen: &str) -> Chess {
        setup(fen, false)
            .and_then(|setup| setup.position)
            .expect("a position the rules accept")
    }

    fn plays(position: &Chess, written: &str) -> Option<String> {
        play(position, written).map(|played| played.san)
    }

    #[test]
    fn one_move_is_understood_however_it_was_written() {
        let start = at(START);
        for written in [
            "Nf3",
            "Ng1f3",
            "Ng1-f3",
            "g1f3",
            "N1f3",
            "Nf3!?",
            "\u{2658}f3",
        ] {
            assert_eq!(plays(&start, written).as_deref(), Some("Nf3"), "{written}");
        }
        assert_eq!(plays(&start, "e2-e4").as_deref(), Some("e4"));
        assert_eq!(plays(&start, "Pe4").as_deref(), Some("e4"));
        assert_eq!(plays(&start, "Nf4"), None);
        assert_eq!(plays(&start, "hello"), None);
        assert_eq!(plays(&start, ""), None);
    }

    #[test]
    fn castling_is_understood_with_letters_with_zeros_and_as_a_king_move() {
        let ready = at("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
        for written in ["O-O", "0-0", "o-o", "e1g1", "O-O+"] {
            let played = play(&ready, written).expect(written);
            assert_eq!(played.san, "O-O", "{written}");
            assert_eq!(played.squares, Some((4, 6)), "{written}");
        }
        assert_eq!(plays(&ready, "0-0-0").as_deref(), Some("O-O-O"));
    }

    #[test]
    fn a_pawn_that_gets_home_becomes_what_the_file_says_or_else_a_queen() {
        let ready = at("8/P6k/8/8/8/8/8/K7 w - - 0 1");
        assert_eq!(plays(&ready, "a8").as_deref(), Some("a8=Q"));
        assert_eq!(plays(&ready, "a8=N").as_deref(), Some("a8=N"));
        assert_eq!(plays(&ready, "a8(R)").as_deref(), Some("a8=R"));
        assert_eq!(plays(&ready, "a7a8b").as_deref(), Some("a8=B"));
    }

    #[test]
    fn a_text_that_could_be_two_moves_is_refused() {
        let twins = at("4k3/8/8/8/8/8/8/N3K1N1 w - - 0 1");
        assert!(plays(&twins, "Ne2").is_some());
        let twins = at("4k3/8/8/8/8/2N3N1/8/4K3 w - - 0 1");
        assert_eq!(plays(&twins, "Ne2"), None);
        assert_eq!(plays(&twins, "Nge2").as_deref(), Some("Nge2"));
    }

    #[test]
    fn a_pass_gives_the_move_to_the_other_side() {
        let played = play(&at(START), "--").expect("a pass");
        assert!(played.position.turn().is_black());
        assert_eq!(played.squares, None);
    }

    #[test]
    fn a_diagram_without_kings_can_be_shown_but_not_played() {
        let formation = setup("8/pp1ppp1p/2p3p1/8/8/8/8/8 w - - 0 1", false).expect("a formation");
        assert!(formation.position.is_none());
        assert_eq!(formation.men[48], b'p');
        assert!(setup("8/8/8/8/8/8/8 w - - 0 1", false).is_none());
        assert!(setup("9/8/8/8/8/8/8/8 w - - 0 1", false).is_none());
        assert!(setup("", false).is_none());
    }

    #[test]
    fn wrong_castling_rights_do_not_cost_the_position() {
        let moved = setup("4k3/8/8/8/8/8/4K3/8 w KQkq - 0 1", false).expect("a position");
        assert!(moved.position.is_some());
    }

    #[test]
    fn squares_are_named_along_the_ranks_from_the_corner_of_white() {
        assert_eq!(square_name(0), "a1");
        assert_eq!(square_name(7), "h1");
        assert_eq!(square_name(28), "e4");
        assert_eq!(square_name(63), "h8");
    }

    #[test]
    fn destinations_name_the_kings_own_square_for_castling() {
        let ready = at("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
        assert!(destinations(&ready, 4).contains(&6));
        assert!(destinations(&ready, 4).contains(&2));
        assert!(destinations(&ready, 30).is_empty());
    }
}
