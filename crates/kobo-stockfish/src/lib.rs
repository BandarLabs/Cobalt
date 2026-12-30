//! Bounded, synchronous Stockfish 10 searches for offline standard chess.
use shakmaty::{fen::Fen, Chess, EnPassantMode};
use std::ffi::{c_char, c_int, CString};
use std::sync::Mutex;

static ENGINE: Mutex<()> = Mutex::new(());

/// Return the best UCI move and score in centipawns for the side to move.
/// Stockfish has global tables. Serialize callers, including concurrent tests.
#[must_use]
pub fn search(initial: &Chess, moves: &[String]) -> Option<(String, i32)> {
    search_with_skill(initial, moves, 20)
}

/// Select a move at Stockfish skill 0–20. The evaluation remains full strength.
#[must_use]
#[allow(unsafe_code)]
pub fn search_with_skill(initial: &Chess, moves: &[String], skill: u8) -> Option<(String, i32)> {
    unsafe extern "C" {
        fn cobalt_search(
            fen: *const c_char,
            moves: *const c_char,
            reply: *mut u8,
            score: *mut c_int,
            skill: c_int,
        ) -> c_int;
    }
    let fen =
        CString::new(Fen::from_position(initial.clone(), EnPassantMode::Legal).to_string()).ok()?;
    if !moves
        .iter()
        .all(|m| matches!(m.len(), 4 | 5) && m.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return None;
    }
    let history = CString::new(moves.join(" ")).ok()?;
    let mut reply = [0_u8; 5];
    let mut score = 0;
    let _guard = ENGINE.lock().ok()?;
    // SAFETY: Both NUL-terminated inputs and the exclusive five-byte and
    // integer outputs live until return. The synchronous bridge retains no
    // pointers, bounds the copy to five bytes and catches C++ exceptions.
    let n = unsafe {
        cobalt_search(
            fen.as_ptr(),
            history.as_ptr(),
            reply.as_mut_ptr(),
            &mut score,
            i32::from(skill.min(20)),
        )
    };
    if !(4..=5).contains(&n) {
        return None;
    }
    let movement = std::str::from_utf8(reply.get(..usize::try_from(n).ok()?)?).ok()?;
    Some((movement.to_owned(), score))
}

#[cfg(test)]
mod tests {
    use super::*;
    use shakmaty::CastlingMode;
    #[test]
    fn mate_and_illegal_histories() {
        let moves = ["f2f3", "e7e5", "g2g4"].map(str::to_owned);
        assert_eq!(search(&Chess::default(), &moves).unwrap().0, "d8h4");
        assert!(search(&Chess::default(), &["e2e5".to_owned()]).is_none());
        let mate = "7k/6Q1/6K1/8/8/8/8/8 b - - 0 1"
            .parse::<Fen>()
            .unwrap()
            .into_position(CastlingMode::Standard)
            .unwrap();
        assert!(search(&mate, &[]).is_none());
    }
}
