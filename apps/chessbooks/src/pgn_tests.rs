use super::*;
use crate::tree::Game;

/// The moves of the game itself, as printed.
fn played(game: &Game) -> String {
    game.moves()
        .iter()
        .map(|node| game.nodes[*node].san.clone())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every line in the game, each written from its own first move.
fn lines(game: &Game) -> Vec<String> {
    (1..game.nodes.len())
        .filter(|node| game.nodes[*node].host.is_some())
        .map(|first| {
            let moves = game
                .line(first)
                .iter()
                .map(|node| game.nodes[*node].san.clone())
                .collect::<Vec<_>>()
                .join(" ");
            format!("{} {moves}", game.number(game.nodes[first].ply).0)
        })
        .collect()
}

fn words(game: &Game, node: usize) -> String {
    game.nodes[node]
        .notes
        .iter()
        .filter_map(|note| match note {
            Note::Words(words) => Some(words.as_str()),
            Note::Line(_) => None,
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn an_ordinary_game_is_read_with_its_headers_and_result() {
    let game = read(
        b"[Event \"Casual\"]\r\n[White \"Morphy, Paul\"]\r\n[Black \"?\"]\r\n[Result \"1-0\"]\r\n\r\n1. e4 e5 2.Nf3 Nc6 3. Bb5 a6 1-0\r\n",
    );
    assert_eq!(game.tag("white"), Some("Morphy, Paul"));
    assert_eq!(game.tag("Black"), None);
    assert_eq!(played(&game), "e4 e5 Nf3 Nc6 Bb5 a6");
    assert_eq!(game.outcome, Outcome::White);
    assert_eq!(game.problem, None);
    assert_eq!(game.label(3), "2. Nf3");
    assert_eq!(game.label(4), "2... Nc6");
}

#[test]
fn a_line_replaces_the_move_before_it_when_nothing_else_is_said() {
    let game = read(b"1. e4 e5 (c5 2. Nf3 (2. c3 d5) 2... d6) 2. Nf3 *");
    assert_eq!(played(&game), "e4 e5 Nf3");
    assert_eq!(lines(&game), ["1 c5 Nf3 d6", "2 c3 d5"]);
}

#[test]
fn a_line_is_put_where_its_number_says_when_the_file_breaks_the_rule() {
    // Books say what might come next before giving the move that did.
    let game = read(b"1. e4 (1... c5 2. Nf3) 1... e5 2. Nf3 (1... e6 2. d4) 2... Nc6 *");
    assert_eq!(played(&game), "e4 e5 Nf3 Nc6");
    assert_eq!(lines(&game), ["1 c5 Nf3", "1 e6 d4"]);
    let first = game.lines_at(1)[0];
    assert_eq!(game.nodes[first].parent, 1);
    assert_eq!(game.nodes[first].host, Some(1));
    let knight = game.moves()[2];
    let second = game.lines_at(knight)[0];
    assert_eq!(game.nodes[second].parent, 1);
    assert_eq!(game.nodes[second].host, Some(knight));
}

#[test]
fn a_line_after_the_last_move_of_a_game_does_not_become_part_of_it() {
    let game = read(b"1. e4 e5 {and now} (2. Nf3 Nc6) *");
    assert_eq!(played(&game), "e4 e5");
    assert_eq!(lines(&game), ["2 Nf3 Nc6"]);
    let first = game.lines_at(2)[0];
    assert_eq!(game.line_start(first), first);
    assert_eq!(game.line_start(2), START);
}

#[test]
fn comments_keep_their_order_and_their_paragraphs() {
    let game = read(
        b"{Before.} 1. e4 {One\nline.\n\nAnother.} (1. d4 {or} d5 {fine}) {After.} e5 ; to the end\n*",
    );
    assert_eq!(words(&game, START), "Before.");
    assert_eq!(words(&game, 1), "One line.\n\nAnother.|After.");
    assert!(matches!(game.nodes[1].notes[1], Note::Line(_)));
    assert_eq!(words(&game, 4), "to the end");
}

#[test]
fn words_between_the_bracket_and_the_move_stay_with_the_line() {
    let game = read(b"1. e4 ({or perhaps} 1. d4) *");
    let first = game.lines_at(1)[0];
    assert_eq!(game.nodes[first].lead, "or perhaps");
    let words_only = read(b"1. e4 ({nothing else}) *");
    assert_eq!(words(&words_only, 1), "(nothing else)");
}

#[test]
fn numbered_signs_become_marks_and_words() {
    let game = read(b"1. e4 $1 e5?! $14 $220 2. Nf3 ! $6 *");
    assert_eq!(game.nodes[1].marks, "!");
    assert_eq!(game.nodes[2].marks, "?!");
    assert_eq!(words(&game, 2), "White is slightly better.");
    assert_eq!(game.nodes[3].marks, "!");
}

#[test]
fn instructions_hidden_in_comments_are_left_out() {
    let game = read(b"1. e4 {[%clk 0:03:00] Good [%csl Ge4] move} e5 {[%eval 0.2]} *");
    assert_eq!(words(&game, 1), "Good move");
    assert!(game.nodes[2].notes.is_empty());
}

#[test]
fn a_move_that_cannot_be_played_ends_the_game_there_and_keeps_the_rest() {
    let game = read(b"1. e4 e5 2. Nf6 Nc6 {still here} 3. Bb5 1-0");
    assert_eq!(played(&game), "e4 e5");
    assert_eq!(words(&game, 2), "2. Nf6 Nc6 still here 3. Bb5");
    assert_eq!(game.outcome, Outcome::White);
    let problem = game.problem.expect("a problem to tell the owner about");
    assert!(problem.contains("2. Nf6"), "{problem}");
}

#[test]
fn a_damaged_line_leaves_the_game_around_it_whole() {
    let game = read(b"1. e4 e5 (1... Qh8 2. d4 (2. c4) Qg8) 2. Nf3 (2. d4 exd5 3. c4) 2... Nc6 *");
    assert_eq!(played(&game), "e4 e5 Nf3 Nc6");
    assert_eq!(game.problem, None);
    assert_eq!(words(&game, 2), "(1... Qh8 2. d4 (2. c4) Qg8)");
    let line = game.lines_at(3)[0];
    assert_eq!(words(&game, line), "2... exd5 3. c4");
}

#[test]
fn unclosed_and_unopened_brackets_and_comments_are_survived() {
    for text in [
        "1. e4 (1. d4 (1. c4 {never closed",
        "1. e4 ) ) e5 }",
        "((((",
        "{",
        "1. e4 [White \"late\"] e5",
        "$ $x 1. 2. 3. ... .",
        "(1... e5)",
        "1. e4 e5 2. Ke2 ; no line end",
        "\u{feff}1. e4",
        "<",
        "1.",
        "-",
    ] {
        let game = read(text.as_bytes());
        assert!(!game.nodes.is_empty(), "{text}");
    }
    let game = read(b"1. e4 ) ) e5 }");
    assert_eq!(played(&game), "e4 e5");
}

#[test]
fn a_file_cut_off_anywhere_still_gives_its_beginning() {
    let whole = "[White \"A\"]\n[FEN \"4k3/8/8/8/8/8/4P3/4K3 w - - 0 1\"]\n\n1. e4 {caf\u{e9}} (1. e3 Kd7 $5) Kd7 2. e5 1/2-1/2";
    for end in 0..whole.len() {
        let game = read(&whole.as_bytes()[..end]);
        assert!(!game.nodes.is_empty());
    }
}

#[test]
fn lines_nested_past_any_sense_are_kept_as_words() {
    let mut text = String::from("1. e4 ");
    for _ in 0..5_000 {
        text.push_str("(1. d4 ");
    }
    text.push_str(&")".repeat(5_000));
    text.push_str(" e5 *");
    let game = read(text.as_bytes());
    assert_eq!(played(&game), "e4 e5");
}

#[test]
fn files_in_the_old_windows_alphabet_keep_their_names_and_dashes() {
    let game = read(b"[White \"M\xfcller\"]\n\n1. e4 {best \x96 I think} *");
    assert_eq!(game.tag("White"), Some("M\u{fc}ller"));
    assert_eq!(words(&game, 1), "best \u{2013} I think");
}

#[test]
fn odd_headers_are_read_as_well_as_they_can_be() {
    assert_eq!(
        tag("[Event \"The \\\"Immortal\\\" game\"]"),
        Some(("Event".to_owned(), "The \"Immortal\" game".to_owned()))
    );
    assert_eq!(
        tag("[White Anderssen]"),
        Some(("White".to_owned(), "Anderssen".to_owned()))
    );
    assert_eq!(
        tag("[White \"Anderssen"),
        Some(("White".to_owned(), "Anderssen".to_owned()))
    );
    assert_eq!(tag("[Site\"\"]"), Some(("Site".to_owned(), String::new())));
    assert_eq!(tag("[]"), None);
    let game = read(b"[White \"A\"][Black \"B\"] [Result \"0-1\"] 1. d4 d5 0-1");
    assert_eq!(game.tag("Black"), Some("B"));
    assert_eq!(game.outcome, Outcome::Black);
    assert_eq!(played(&game), "d4 d5");
}

#[test]
fn a_game_from_a_position_counts_from_the_number_it_gives() {
    let game = read(b"[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 0 40\"]\n\n40... Kd7 41. e4 Ke6 *");
    assert_eq!(game.label(1), "40... Kd7");
    assert_eq!(game.label(2), "41. e4");
    assert!(game.placed && game.has_board());
}

#[test]
fn other_rules_and_unreadable_positions_are_given_as_words() {
    let game = read(b"[Variant \"Crazyhouse\"]\n\n1. e4 d5 2. exd5 *");
    assert_eq!(game.nodes.len(), 1);
    assert_eq!(words(&game, START), "1. e4 d5 2. exd5");
    assert!(game.problem.is_some());
    let game = read(b"[FEN \"nonsense\"]\n\n1. e4 *");
    assert!(!game.has_board());
    assert_eq!(words(&game, START), "1. e4");
}

#[test]
fn a_shuffled_start_castles_by_its_own_rules() {
    let game =
        read(b"[Variant \"Chess960\"]\n[FEN \"4k3/8/8/8/8/8/8/4KR2 w F - 0 1\"]\n\n1. O-O *");
    assert_eq!(played(&game), "O-O");
}

#[test]
fn a_page_of_words_has_no_board() {
    let game = read(b"[Title \"Introduction\"]\n\n{The first thing.} *");
    assert!(!game.has_board());
}

#[test]
fn signs_written_out_do_not_stop_the_game() {
    let game = read(b"1. e4 += e5 +/- 2. Nf3 N Nc6 e.p. ch *");
    assert_eq!(played(&game), "e4 e5 Nf3 Nc6");
    assert_eq!(words(&game, 3), "A new move.");
}

#[test]
fn a_result_inside_a_line_does_not_end_the_game() {
    let game = read(b"1. e4 (1. d4 d5 1-0) e5 0-1");
    assert_eq!(played(&game), "e4 e5");
    assert_eq!(game.outcome, Outcome::Black);
}
