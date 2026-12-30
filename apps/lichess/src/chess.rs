//! Chess rules and position reconstruction.
//!
//! Lichess remains authoritative. This module is used to reject impossible
//! taps before a request is sent and to render only positions reconstructed
//! from server-acknowledged UCI moves.

use shakmaty::{
    fen::Fen,
    san::{San, SanPlus},
    uci::UciMove,
    CastlingMode, Chess, Color as ChessColor, EnPassantMode, Position,
};

pub const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Replayed {
    pub fen: String,
    pub last_san: Option<String>,
    pub check: bool,
}

pub fn normalize_initial(initial: &str) -> Option<String> {
    if initial.is_empty() || initial == "startpos" {
        Some(START.to_owned())
    } else {
        position(initial)
            .map(|position| Fen::from_position(position, EnPassantMode::Legal).to_string())
    }
}

pub fn legal(fen: &str, uci: &str) -> bool {
    move_for(fen, uci).is_some()
}

pub fn destinations(fen: &str, from: &str) -> std::collections::BTreeSet<String> {
    let Some(position) = position(fen) else {
        return std::collections::BTreeSet::new();
    };
    position
        .legal_moves()
        .iter()
        .map(|movement| movement.to_uci(CastlingMode::Standard).to_string())
        .filter(|uci| uci.starts_with(from))
        .filter_map(|uci| uci.get(2..4).map(str::to_owned))
        .collect()
}

pub fn play(fen: &str, uci: &str) -> Option<(String, String)> {
    let position = position(fen)?;
    let movement = UciMove::from_ascii(uci.as_bytes())
        .ok()?
        .to_move(&position)
        .ok()?;
    let san = San::from_move(&position, &movement).to_string();
    let next = position.play(&movement).ok()?;
    Some((
        Fen::from_position(next, EnPassantMode::Legal).to_string(),
        san,
    ))
}

pub fn replay(initial: &str, moves: &[String]) -> Option<Replayed> {
    let mut fen = normalize_initial(initial)?;
    let mut last_san = None;
    for movement in moves {
        let (next, san) = play(&fen, movement)?;
        fen = next;
        last_san = Some(san);
    }
    Some(Replayed {
        check: position(&fen)?.is_check(),
        fen,
        last_san,
    })
}

pub fn side_to_move(fen: &str) -> Option<char> {
    match fen.split_whitespace().nth(1)? {
        "w" => Some('w'),
        "b" => Some('b'),
        _ => None,
    }
}

pub fn piece_at(fen: &str, square: &str) -> Option<char> {
    let bytes = square.as_bytes();
    if bytes.len() != 2 || !matches!(bytes[0], b'a'..=b'h') || !matches!(bytes[1], b'1'..=b'8') {
        return None;
    }
    let wanted_file = usize::from(bytes[0] - b'a');
    let wanted_rank = usize::from(b'8' - bytes[1]);
    for (rank_index, rank) in fen.split_whitespace().next()?.split('/').enumerate() {
        if rank_index != wanted_rank {
            continue;
        }
        let mut file = 0_usize;
        for character in rank.chars() {
            if let Some(empty) = character.to_digit(10) {
                file = file.saturating_add(usize::try_from(empty).ok()?);
            } else {
                if file == wanted_file {
                    return Some(character);
                }
                file = file.saturating_add(1);
            }
        }
        return None;
    }
    None
}

pub fn piece_belongs_to(fen: &str, square: &str, color: char) -> bool {
    piece_at(fen, square).is_some_and(|piece| match color {
        'w' => piece.is_ascii_uppercase(),
        'b' => piece.is_ascii_lowercase(),
        _ => false,
    })
}

pub fn promotion_choices(fen: &str, from: &str, to: &str) -> Vec<char> {
    let promotes = matches!(
        (piece_at(fen, from), to.as_bytes().get(1)),
        (Some('P'), Some(b'8')) | (Some('p'), Some(b'1'))
    );
    if !promotes {
        return Vec::new();
    }
    ['q', 'r', 'b', 'n']
        .into_iter()
        .filter(|promotion| legal(fen, &format!("{from}{to}{promotion}")))
        .collect()
}

/// Standard openings cost no search. These few replies are hand-picked and
/// apply only to a fresh board. All later searches include the game history.
pub fn computer_move(
    initial: &str,
    moves: &[String],
    fen: &str,
    skill: u8,
    before_search: impl FnOnce(),
) -> Option<String> {
    let pos = position(fen)?;
    let legal_moves = pos.legal_moves();
    if legal_moves.len() <= 1 {
        return legal_moves
            .first()
            .map(|m| m.to_uci(CastlingMode::Standard).to_string());
    }
    let opening = match moves {
        [] => Some("e2e4"),
        [m] if m == "e2e4" => Some("c7c5"),
        [m] if m == "d2d4" || m == "g1f3" => Some("g8f6"),
        [m] if m == "c2c4" => Some("e7e5"),
        _ => None,
    };
    if initial == START {
        if let Some(reply) = opening.filter(|reply| legal(fen, reply)) {
            return Some(reply.to_owned());
        }
    }
    before_search();
    // An interrupted search must not strand an offline game on Kobo's turn.
    kobo_stockfish::search_with_skill(&position(initial)?, moves, skill)
        .map(|(reply, _)| reply)
        .filter(|reply| legal(fen, reply))
        .or_else(|| {
            legal_moves
                .first()
                .map(|m| m.to_uci(CastlingMode::Standard).to_string())
        })
}

/// Whether the side to move stands in check, so a refused move can say why.
pub fn in_check(fen: &str) -> bool {
    position(fen).is_some_and(|position| position.is_check())
}

/// Refuse a draw with a lead of more than a pawn. The returned score is
/// from the side to move, usually the human offering the draw.
pub fn accepts_draw(fen: &str, color: char) -> bool {
    // No move has been played. A shallow search can value the first move
    // at more than a pawn on the reader. No search is needed for this offer.
    if fen == START {
        return true;
    }
    let Some((_, score)) = position(fen).and_then(|p| kobo_stockfish::search(&p, &[])) else {
        return true;
    };
    let advantage = if side_to_move(fen) == Some(color) {
        score
    } else {
        -score
    };
    advantage <= 100
}

pub fn terminal(fen: &str) -> Option<(&'static str, Option<char>)> {
    let position = position(fen)?;
    if position.is_checkmate() {
        let winner = match side_to_move(fen)? {
            'w' => 'b',
            'b' => 'w',
            _ => return None,
        };
        Some(("mate", Some(winner)))
    } else if position.is_stalemate() || position.is_insufficient_material() {
        Some(("stalemate", None))
    } else {
        None
    }
}

pub fn has_mating_material(fen: &str, color: char) -> bool {
    let color = match color {
        'w' => ChessColor::White,
        'b' => ChessColor::Black,
        _ => return false,
    };
    position(fen).is_some_and(|position| !position.has_insufficient_material(color))
}

/// Replays normal PGN movetext through the move that creates a puzzle position.
pub fn puzzle_position(pgn: &str, initial_ply: usize) -> Option<String> {
    let puzzle_ply = initial_ply.checked_add(1)?;
    let mut position = Chess::default();
    let mut played = 0;
    for token in pgn.split_whitespace() {
        if token.starts_with('[')
            || token.ends_with(']')
            || token.contains('"')
            || token.ends_with('.')
            || token
                .chars()
                .all(|character| character.is_ascii_digit() || character == '.')
            || matches!(token, "1-0" | "0-1" | "1/2-1/2" | "*")
        {
            continue;
        }
        if played == puzzle_ply {
            break;
        }
        let san = SanPlus::from_ascii(
            token
                .trim_matches(|character: char| character == '!' || character == '?')
                .as_bytes(),
        )
        .ok()?;
        let movement = san.san.to_move(&position).ok()?;
        position = position.play(&movement).ok()?;
        played += 1;
    }
    (played == puzzle_ply).then(|| Fen::from_position(position, EnPassantMode::Legal).to_string())
}

fn position(fen: &str) -> Option<Chess> {
    fen.parse::<Fen>()
        .ok()?
        .into_position(CastlingMode::Standard)
        .ok()
}

fn move_for(fen: &str, uci: &str) -> Option<shakmaty::Move> {
    let position = position(fen)?;
    UciMove::from_ascii(uci.as_bytes())
        .ok()?
        .to_move(&position)
        .ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn unavailable_engine_history_still_returns_a_legal_move() {
        let reply = computer_move(START, &["e2e5".into()], START, 0, || {}).unwrap();
        assert!(legal(START, &reply));
        for skill in [0, 10, 20] {
            let reply = computer_move(
                START,
                &["g2g3".into()],
                &replay(START, &["g2g3".into()]).unwrap().fen,
                skill,
                || {},
            )
            .unwrap();
            assert!(legal(&replay(START, &["g2g3".into()]).unwrap().fen, &reply));
        }
    }
    use super::{
        accepts_draw, computer_move, in_check, legal, piece_at, piece_belongs_to, play,
        promotion_choices, puzzle_position, replay, terminal, START,
    };
    use shakmaty::{fen::Fen, perft, CastlingMode, Chess};

    #[test]
    fn standard_opening_moves_are_legal_and_replay_only_acknowledged_moves() {
        let (after, san) = play(START, "e2e4").expect("legal opening move");
        assert_eq!(san, "e4");
        assert!(legal(&after, "c7c5"));
        assert!(!legal(&after, "e2e5"));
        let replayed =
            replay("startpos", &["e2e4".to_owned(), "c7c5".to_owned()]).expect("server moves");
        assert_eq!(replayed.last_san.as_deref(), Some("c5"));
        assert_eq!(piece_at(&replayed.fen, "c5"), Some('p'));
    }

    #[test]
    fn special_moves_are_legal_only_when_the_server_position_allows_them() {
        let castle = "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1";
        assert!(legal(castle, "e1g1"));
        let en_passant = "8/8/8/3pP3/8/8/8/4K2k w - d6 0 1";
        assert!(legal(en_passant, "e5d6"));
        let promotion = "8/P7/8/8/8/8/8/4K2k w - - 0 1";
        assert_eq!(
            promotion_choices(promotion, "a7", "a8"),
            ['q', 'r', 'b', 'n']
        );
        let ordinary_capture = "4k3/8/5n2/4P3/8/8/8/4K3 w - - 0 1";
        assert!(promotion_choices(ordinary_capture, "e5", "f6").is_empty());
        let pinned = "4r2k/8/8/8/8/8/4N3/4K3 w - - 0 1";
        assert!(!legal(pinned, "e2c1"));
    }

    #[test]
    fn ownership_is_read_from_the_reconstructed_position() {
        assert!(piece_belongs_to(START, "e2", 'w'));
        assert!(!piece_belongs_to(START, "e7", 'w'));
    }

    #[test]
    fn perft_start_position_remains_the_rules_oracle() {
        let position: Chess = START
            .parse::<Fen>()
            .expect("fen")
            .into_position(CastlingMode::Standard)
            .expect("position");
        assert_eq!(perft(&position, 2), 400);
    }

    #[test]
    fn pgn_replay_includes_the_move_that_creates_the_puzzle() {
        let fen = puzzle_position("1. e4 e5 2. Nf3 Nc6", 2).expect("position");
        assert!(legal(&fen, "b8c6"));
    }

    #[test]
    fn the_engine_takes_a_draw_in_a_level_game_and_refuses_one_it_is_winning() {
        // The opening is level, so either side takes the draw.
        assert!(accepts_draw(START, 'b'));
        assert!(accepts_draw(START, 'w'));
        // Black is a queen up with White to move: Black refuses, and
        // White, the side that is losing, would gladly take it.
        let queen_up = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNB1KBNR w KQkq - 0 1";
        assert!(!accepts_draw(queen_up, 'b'));
        assert!(accepts_draw(queen_up, 'w'));
    }

    #[test]
    fn a_piece_about_to_be_taken_already_counts_against_its_side() {
        // Material is level, but White's queen on h5 stands en prise to the
        // knight on f6 with Black to move, so Black is as good as a queen up.
        let hanging = "rnbqkb1r/pppppppp/5n2/7Q/8/8/PPPPPPPP/RNB1KBNR b KQkq - 0 1";
        assert!(!accepts_draw(hanging, 'b'));
    }

    #[test]
    fn check_is_read_for_the_side_to_move() {
        assert!(!in_check(START));
        assert!(in_check("4k3/8/8/8/8/8/8/R3K2r w - - 0 1"));
    }

    #[test]
    fn computer_uses_the_opening_then_finds_mate_after_an_unusual_line() {
        let (after, _) = play(START, "e2e4").unwrap();
        assert_eq!(
            computer_move(START, &["e2e4".to_owned()], &after, 20, || panic!(
                "book move searched"
            ))
            .as_deref(),
            Some("c7c5")
        );
        let moves = ["f2f3", "e7e5", "g2g4"].map(str::to_owned);
        let pos = replay(START, &moves).unwrap();
        assert_eq!(
            computer_move(START, &moves, &pos.fen, 20, || {}).as_deref(),
            Some("d8h4")
        );
        assert!(
            computer_move(START, &[], "7k/6Q1/6K1/8/8/8/8/8 b - - 0 1", 20, || panic!(
                "mate searched"
            ))
            .is_none()
        );
        assert_eq!(
            terminal("7k/6Q1/6K1/8/8/8/8/8 b - - 0 1"),
            Some(("mate", Some('w')))
        );
    }
}
