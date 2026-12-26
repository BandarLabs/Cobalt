//! The rules of Go: placing, capturing, ko, handicap and the two ways of counting.
//!
//! Points are numbered from the top left, row by row, so the same number
//! means the same place in a game, a problem and a game record.

pub const MAX_LINES: usize = 19;

/// White's points for playing second, in half points: 7.5 when counting by
/// area.
pub const KOMI_HALVES: i32 = 15;

/// The two ways of counting a game. They nearly always agree on who won.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Counting {
    /// Stones on the board and the empty points they surround.
    #[default]
    Area,
    /// The empty points surrounded and the stones captured, as in Japan.
    Territory,
}

impl Counting {
    /// The points White is given for playing second, in half points. An area
    /// count gives a point for each handicap stone too, because each of them
    /// already counts for Black.
    #[must_use]
    pub fn komi_halves(self, handicap: usize) -> i32 {
        match (self, handicap) {
            (Self::Area, 0 | 1) => KOMI_HALVES,
            (Self::Territory, 0 | 1) => KOMI_HALVES - 2,
            (Self::Area, stones) => 1 + 2 * i32::try_from(stones).unwrap_or(0),
            (Self::Territory, _) => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Stone {
    Black,
    White,
}

impl Stone {
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Black => Self::White,
            Self::White => Self::Black,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Black => "Black",
            Self::White => "White",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Black => 0,
            Self::White => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Move {
    Play(usize),
    Pass,
}

/// Why a stone may not go where it was put.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Taken,
    NoLiberty,
    /// The board would look as it did after an earlier move. The ordinary ko
    /// is the shortest case of this, and the same rule ends the longer ones.
    Repeats,
    Outside,
}

impl Refusal {
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Taken => "There is a stone there",
            Self::NoLiberty => "No liberty there",
            Self::Repeats => "Ko. Play elsewhere first",
            Self::Outside => "That is off the board",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Board {
    lines: usize,
    points: Vec<Option<Stone>>,
}

impl Board {
    #[must_use]
    pub fn new(lines: usize) -> Self {
        let lines = lines.clamp(2, MAX_LINES);
        Self {
            lines,
            points: vec![None; lines * lines],
        }
    }

    #[must_use]
    pub const fn lines(&self) -> usize {
        self.lines
    }

    /// How many points the board has.
    #[must_use]
    pub fn size(&self) -> usize {
        self.points.len()
    }

    #[must_use]
    pub fn at(&self, point: usize) -> Option<Stone> {
        self.points.get(point).copied().flatten()
    }

    /// Sets a point without playing on it, for handicap stones and positions.
    pub fn set(&mut self, point: usize, stone: Option<Stone>) {
        if let Some(slot) = self.points.get_mut(point) {
            *slot = stone;
        }
    }

    pub fn neighbours(&self, point: usize) -> impl Iterator<Item = usize> {
        let lines = self.lines;
        let (column, row) = (point % lines, point / lines);
        [
            (row > 0).then(|| point - lines),
            (column > 0).then(|| point - 1),
            (column + 1 < lines).then_some(point + 1),
            (row + 1 < lines).then_some(point + lines),
        ]
        .into_iter()
        .flatten()
    }

    /// The stones joined to the one at `point`, and how many liberties they
    /// have between them. Empty when there is no stone there.
    #[must_use]
    pub fn chain(&self, point: usize) -> (Vec<usize>, usize) {
        let Some(colour) = self.at(point) else {
            return (Vec::new(), 0);
        };
        let mut met = vec![false; self.points.len()];
        let mut stones = vec![point];
        met[point] = true;
        let mut liberties = 0;
        let mut next = 0;
        while next < stones.len() {
            for near in self.neighbours(stones[next]) {
                if met[near] {
                    continue;
                }
                match self.at(near) {
                    None => {
                        met[near] = true;
                        liberties += 1;
                    }
                    Some(stone) if stone == colour => {
                        met[near] = true;
                        stones.push(near);
                    }
                    Some(_) => {}
                }
            }
            next += 1;
        }
        (stones, liberties)
    }

    /// Plays a stone and returns what it captured. The board is unchanged
    /// when the move is refused. Ko is the game's business, not the board's:
    /// it depends on what was played before.
    ///
    /// # Errors
    ///
    /// Refuses a point with a stone on it, one off the board, and a move that
    /// would leave its own stones without a liberty.
    pub fn place(&mut self, point: usize, stone: Stone) -> Result<Vec<usize>, Refusal> {
        match self.points.get(point) {
            None => return Err(Refusal::Outside),
            Some(Some(_)) => return Err(Refusal::Taken),
            Some(None) => {}
        }
        self.points[point] = Some(stone);
        let captured = self.remove_breathless(point, stone.other());
        if captured.is_empty() && self.chain(point).1 == 0 {
            self.points[point] = None;
            return Err(Refusal::NoLiberty);
        }
        Ok(captured)
    }

    /// Plays a move from a game record as it was written.
    ///
    /// Records hold moves these rules refuse: a stone on a stone, or a
    /// suicide under other rules. The record says it was played, so it is
    /// shown, and any stones left without a liberty come off. Returns how many
    /// of the other side's did.
    pub fn place_as_recorded(&mut self, point: usize, stone: Stone) -> usize {
        if point >= self.points.len() {
            return 0;
        }
        self.points[point] = Some(stone);
        let taken = self.remove_breathless(point, stone.other()).len();
        if taken == 0 && self.chain(point).1 == 0 {
            for dead in self.chain(point).0 {
                self.points[dead] = None;
            }
        }
        taken
    }

    /// Takes off every chain of `colour` beside `point` with no liberty left.
    fn remove_breathless(&mut self, point: usize, colour: Stone) -> Vec<usize> {
        let mut captured = Vec::new();
        let beside: Vec<usize> = self.neighbours(point).collect();
        for near in beside {
            if self.points[near] != Some(colour) {
                continue;
            }
            let (stones, liberties) = self.chain(near);
            if liberties == 0 {
                for &dead in &stones {
                    self.points[dead] = None;
                }
                captured.extend(stones);
            }
        }
        captured
    }

    #[cfg(test)]
    pub fn stones(&self, colour: Stone) -> usize {
        self.points
            .iter()
            .filter(|point| **point == Some(colour))
            .count()
    }

    /// A number standing for the whole position, for finding repeats.
    fn fingerprint(&self) -> u64 {
        self.points
            .iter()
            .enumerate()
            .filter_map(|(point, stone)| stone.map(|stone| (point, stone)))
            .fold(0, |sum, (point, stone)| {
                sum ^ scramble((point * 2 + stone.index()) as u64)
            })
    }

    /// Whose area each point is once the `dead` stones are taken off: every
    /// stone counts for its own side, and an empty stretch for the side that
    /// alone surrounds it.
    #[must_use]
    pub fn owners(&self, dead: &[bool]) -> Vec<Option<Stone>> {
        let mut settled = self.clone();
        for (point, slot) in settled.points.iter_mut().enumerate() {
            if dead.get(point).copied().unwrap_or(false) {
                *slot = None;
            }
        }
        let mut owners = settled.points.clone();
        let mut met = vec![false; owners.len()];
        for start in 0..owners.len() {
            if met[start] || settled.points[start].is_some() {
                continue;
            }
            let mut stretch = vec![start];
            met[start] = true;
            let mut touches = [false; 2];
            let mut next = 0;
            while next < stretch.len() {
                for near in settled.neighbours(stretch[next]) {
                    match settled.at(near) {
                        Some(stone) => touches[stone.index()] = true,
                        None if !met[near] => {
                            met[near] = true;
                            stretch.push(near);
                        }
                        None => {}
                    }
                }
                next += 1;
            }
            let owner = match touches {
                [true, false] => Some(Stone::Black),
                [false, true] => Some(Stone::White),
                _ => None,
            };
            for point in stretch {
                owners[point] = owner;
            }
        }
        owners
    }
}

/// Spreads a small number over sixty-four bits.
const fn scramble(value: u64) -> u64 {
    let mut mixed = value.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 31)
}

/// How far the marked points stand from the edge.
const fn star_line(lines: usize) -> usize {
    if lines >= 13 {
        3
    } else {
        2
    }
}

/// The dots printed on the board.
#[must_use]
pub fn star_points(lines: usize) -> Vec<usize> {
    if !(7..=MAX_LINES).contains(&lines) {
        return Vec::new();
    }
    let (low, middle) = (star_line(lines), lines / 2);
    let high = lines - 1 - low;
    let mut places = vec![(low, low), (high, low), (low, high), (high, high)];
    if lines % 2 == 1 {
        places.push((middle, middle));
        if lines >= 15 {
            places.extend([(middle, low), (low, middle), (high, middle), (middle, high)]);
        }
    }
    places
        .into_iter()
        .map(|(column, row)| row * lines + column)
        .collect()
}

/// The most handicap stones a board has places for.
#[must_use]
pub const fn most_handicap(lines: usize) -> usize {
    if lines >= 13 {
        9
    } else {
        5
    }
}

/// Where a handicap goes: the corners first, then the middle, in the order
/// the stones are set out by custom.
#[must_use]
pub fn handicap_points(lines: usize, stones: usize) -> Vec<usize> {
    let (low, middle) = (star_line(lines), lines / 2);
    let high = lines - 1 - low;
    let corners = [(high, low), (low, high), (high, high), (low, low)];
    let sides = [(low, middle), (high, middle), (middle, low), (middle, high)];
    let stones = stones.min(most_handicap(lines));
    if stones < 2 {
        return Vec::new();
    }
    let mut places: Vec<(usize, usize)> = corners.into_iter().take(stones).collect();
    if stones > 4 {
        places.extend(sides.into_iter().take((stones - 4) / 2 * 2));
        if stones % 2 == 1 {
            places.push((middle, middle));
        }
    }
    places
        .into_iter()
        .map(|(column, row)| row * lines + column)
        .collect()
}

/// "7.5", "3", "0.5".
#[must_use]
pub fn halves(value: i32) -> String {
    if value % 2 == 0 {
        (value / 2).to_string()
    } else {
        format!("{}.5", value / 2)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Score {
    pub black: i32,
    pub white: i32,
    pub komi_halves: i32,
}

impl Score {
    #[must_use]
    pub fn of(owners: &[Option<Stone>], komi_halves: i32) -> Self {
        let count = |colour| {
            i32::try_from(
                owners
                    .iter()
                    .filter(|owner| **owner == Some(colour))
                    .count(),
            )
            .unwrap_or(0)
        };
        Self {
            black: count(Stone::Black),
            white: count(Stone::White),
            komi_halves,
        }
    }

    /// How far Black is ahead, in half points.
    #[must_use]
    pub const fn lead(self) -> i32 {
        2 * (self.black - self.white) - self.komi_halves
    }

    /// White's points with the points White is given.
    #[must_use]
    pub fn white_total(self) -> String {
        halves(2 * self.white + self.komi_halves)
    }

    #[must_use]
    pub fn words(self) -> String {
        match self.lead() {
            0 => "A draw".to_owned(),
            lead => {
                let winner = if lead > 0 { Stone::Black } else { Stone::White };
                let by = halves(lead.abs());
                let unit = if by == "1" { "point" } else { "points" };
                format!("{} wins by {by} {unit}", winner.name())
            }
        }
    }
}

/// A game in progress: where it started, what has been played and what the
/// board looked like after every move.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Game {
    start: Board,
    first: Stone,
    board: Board,
    turn: Stone,
    handicap: usize,
    moves: Vec<Move>,
    seen: Vec<u64>,
    last_capture: usize,
    /// How many stones each side has captured: Black first.
    taken: [usize; 2],
}

impl Game {
    #[must_use]
    pub fn new(lines: usize, handicap: usize) -> Self {
        let mut board = Board::new(lines);
        let places = handicap_points(board.lines(), handicap);
        for &point in &places {
            board.set(point, Some(Stone::Black));
        }
        // White plays first after a handicap: the stones were Black's move.
        let first = if places.is_empty() {
            Stone::Black
        } else {
            Stone::White
        };
        let mut game = Self::from_position(board, first);
        game.handicap = places.len();
        game
    }

    #[must_use]
    pub fn from_position(board: Board, first: Stone) -> Self {
        Self {
            seen: vec![board.fingerprint()],
            start: board.clone(),
            board,
            first,
            turn: first,
            handicap: 0,
            moves: Vec::new(),
            last_capture: 0,
            taken: [0; 2],
        }
    }

    #[must_use]
    pub const fn board(&self) -> &Board {
        &self.board
    }

    #[must_use]
    pub const fn turn(&self) -> Stone {
        self.turn
    }

    #[must_use]
    pub const fn handicap(&self) -> usize {
        self.handicap
    }

    #[must_use]
    pub fn moves(&self) -> &[Move] {
        &self.moves
    }

    /// How many stones the last move took.
    #[must_use]
    pub const fn last_capture(&self) -> usize {
        self.last_capture
    }

    /// How many stones each side has captured: Black first.
    #[must_use]
    pub const fn taken(&self) -> [usize; 2] {
        self.taken
    }

    /// The point where a stone would only bring the last position back.
    #[must_use]
    pub fn ko(&self) -> Option<usize> {
        // Only a stone that has just taken one other can leave a ko.
        if self.last_capture != 1 {
            return None;
        }
        let last = self.last_stone()?;
        self.board
            .neighbours(last)
            .find(|&point| self.allows(point) == Err(Refusal::Repeats))
    }

    #[must_use]
    pub fn last_stone(&self) -> Option<usize> {
        match self.moves.last() {
            Some(Move::Play(point)) => Some(*point),
            _ => None,
        }
    }

    /// Two passes in a row stop the game for counting.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.moves.ends_with(&[Move::Pass, Move::Pass])
    }

    /// # Errors
    ///
    /// Says why the move is against the rules.
    pub fn play(&mut self, choice: Move) -> Result<(), Refusal> {
        let taken = match choice {
            Move::Pass => 0,
            Move::Play(point) => {
                let mut next = self.board.clone();
                let taken = next.place(point, self.turn)?.len();
                let mark = next.fingerprint();
                if self.seen.contains(&mark) {
                    return Err(Refusal::Repeats);
                }
                self.board = next;
                self.seen.push(mark);
                taken
            }
        };
        self.last_capture = taken;
        self.taken[self.turn.index()] += taken;
        self.moves.push(choice);
        self.turn = self.turn.other();
        Ok(())
    }

    /// # Errors
    ///
    /// Says why a stone at `point` would be against the rules.
    pub fn allows(&self, point: usize) -> Result<(), Refusal> {
        self.clone().play(Move::Play(point))
    }

    /// Takes back the last `count` moves. The game is played again from the
    /// start: a capture is not worth remembering when putting it back takes
    /// less time than one screen update.
    pub fn take_back(&mut self, count: usize) -> bool {
        if count == 0 || self.moves.is_empty() {
            return false;
        }
        let kept = self.moves.len().saturating_sub(count);
        let moves = std::mem::take(&mut self.moves);
        let mut again = Self::from_position(self.start.clone(), self.first);
        again.handicap = self.handicap;
        for &choice in &moves[..kept] {
            // Every one of these was legal the first time, from here.
            let _ = again.play(choice);
        }
        *self = again;
        true
    }

    #[must_use]
    pub fn score(&self, dead: &[bool], counting: Counting, komi_halves: i32) -> Score {
        let owners = self.board.owners(dead);
        let mut score = Score::of(&owners, komi_halves);
        if counting == Counting::Territory {
            // A stone counts for nothing where it stands. A dead one leaves
            // a point behind and is a prisoner besides.
            let mut sides = self.taken;
            for (point, owner) in owners.iter().enumerate() {
                let is_dead = dead.get(point).copied().unwrap_or(false);
                let stone = self.board.at(point);
                if let Some(stone) = stone.filter(|_| is_dead) {
                    sides[stone.other().index()] += 1;
                }
                if let (Some(owner), true) = (owner, stone.is_none() || is_dead) {
                    sides[owner.index()] += 1;
                }
            }
            let whole = |side: usize| i32::try_from(side).unwrap_or(0);
            (score.black, score.white) = (whole(sides[0]), whole(sides[1]));
        }
        score
    }
}

/// A point as two letters, the way SGF writes it: column, then row, from the
/// top left. The same letters serve the saved game and the problem file.
#[must_use]
pub fn letters(point: usize, lines: usize) -> String {
    let letter = |index: usize| char::from(b'a' + u8::try_from(index).unwrap_or(0));
    String::from_iter([letter(point % lines), letter(point / lines)])
}

#[must_use]
pub fn from_letters(text: &str, lines: usize) -> Option<usize> {
    let &[column, row] = text.as_bytes() else {
        return None;
    };
    let index = |letter: u8| {
        letter
            .is_ascii_lowercase()
            .then(|| usize::from(letter - b'a'))
            .filter(|index| *index < lines)
    };
    Some(index(row)? * lines + index(column)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A position drawn as text: `x` Black, `o` White, `.` empty.
    fn board(rows: &[&str]) -> Board {
        let mut board = Board::new(rows.len());
        for (row, line) in rows.iter().enumerate() {
            for (column, mark) in line.chars().enumerate() {
                let stone = match mark {
                    'x' => Some(Stone::Black),
                    'o' => Some(Stone::White),
                    _ => None,
                };
                board.set(row * rows.len() + column, stone);
            }
        }
        board
    }

    #[test]
    fn a_chain_with_no_liberty_left_is_taken_off() {
        let mut position = board(&[".x...", "xo...", ".x...", ".....", "....."]);
        let taken = position.place(7, Stone::Black).expect("legal");
        assert_eq!(taken, [6]);
        assert_eq!(position.at(6), None);
    }

    #[test]
    fn one_move_can_take_several_chains() {
        // Black at the centre of the cross takes a white chain on each side.
        let mut position = board(&[
            ".xoo.x.", // White's three chains all have the marked point left.
            "xoo.oox", ".xxoxx.", "..xox..", "...x...", ".......", ".......",
        ]);
        // Close the liberties outside, leaving only the point between them.
        position.set(4, Some(Stone::Black));
        let taken = position.place(10, Stone::Black);
        let taken = taken.expect("taking makes room, so it is not suicide");
        assert_eq!(taken.len(), 8);
        for point in [2, 3, 8, 9, 11, 12, 17, 24] {
            assert_eq!(position.at(point), None, "point {point}");
        }
    }

    #[test]
    fn a_stone_with_no_liberty_is_refused_and_leaves_the_board_alone() {
        let mut position = board(&[".x...", "x....", ".....", ".....", "....."]);
        let before = position.clone();
        assert_eq!(position.place(0, Stone::White), Err(Refusal::NoLiberty));
        assert_eq!(position, before);
        assert_eq!(position.place(0, Stone::Black), Ok(Vec::new()));
    }

    #[test]
    fn filling_the_last_liberty_of_your_own_chain_is_refused() {
        let mut position = board(&["x.o..", "xoo..", "oo...", ".....", "....."]);
        assert_eq!(position.place(1, Stone::Black), Err(Refusal::NoLiberty));
        // White may play there, because it takes the two black stones.
        assert_eq!(position.place(1, Stone::White).map(|t| t.len()), Ok(2));
    }

    fn ko() -> Game {
        let position = board(&[".xo..", "xo.o.", ".xo..", ".....", "....."]);
        Game::from_position(position, Stone::Black)
    }

    #[test]
    fn a_ko_cannot_be_taken_back_at_once_but_can_after_a_move_elsewhere() {
        let mut game = ko();
        game.play(Move::Play(7)).expect("Black takes the ko");
        assert_eq!(game.board().at(6), None);
        assert_eq!(game.play(Move::Play(6)), Err(Refusal::Repeats));
        game.play(Move::Play(20)).expect("a move elsewhere");
        game.play(Move::Play(24)).expect("Black answers it");
        game.play(Move::Play(6))
            .expect("the board is different now");
        assert_eq!(game.board().at(7), None);
        assert_eq!(game.last_capture(), 1);
    }

    #[test]
    fn a_pass_on_each_side_does_not_let_a_position_come_back() {
        let mut game = ko();
        game.play(Move::Play(7)).expect("Black takes the ko");
        game.play(Move::Pass).expect("pass");
        game.play(Move::Pass).expect("pass");
        assert!(game.stopped());
        assert_eq!(game.play(Move::Play(6)), Err(Refusal::Repeats));
    }

    #[test]
    fn taking_two_stones_and_being_retaken_is_not_a_ko() {
        // White takes two in the corner, then Black takes the stone that did.
        let position = board(&["xx.o.", "oox..", "..o..", ".....", "....."]);
        let mut game = Game::from_position(position, Stone::White);
        game.play(Move::Play(2)).expect("White takes two");
        assert_eq!(game.last_capture(), 2);
        assert_eq!(game.board().at(0), None);
        assert_eq!(game.allows(1), Ok(()));
    }

    #[test]
    fn taking_back_moves_restores_captures_and_the_ko() {
        let mut game = ko();
        let before = game.clone();
        game.play(Move::Play(7)).expect("Black takes the ko");
        let taken = game.clone();
        game.play(Move::Play(20)).expect("elsewhere");
        assert!(game.take_back(1));
        assert_eq!(game, taken);
        assert_eq!(game.play(Move::Play(6)), Err(Refusal::Repeats));
        assert!(game.take_back(5));
        assert_eq!(game, before);
        assert!(!game.take_back(1));
    }

    #[test]
    fn area_counts_stones_and_the_points_they_alone_surround() {
        let position = board(&[".xo..", "xxo..", "ooo..", ".....", "....."]);
        let owners = position.owners(&[false; 25]);
        let score = Score::of(&owners, KOMI_HALVES);
        assert_eq!((score.black, score.white), (4, 21));
        assert_eq!(score.words(), "White wins by 24.5 points");
    }

    #[test]
    fn dead_stones_come_off_before_the_count_and_give_their_points() {
        let position = board(&[".x.o.", ".xoo.", ".xo..", ".xoo.", "ox.o."]);
        let mut dead = vec![false; 25];
        let alive = Score::of(&position.owners(&dead), 0);
        // The white stone in the corner spoils Black's whole left side.
        assert_eq!(alive.black, 5);
        dead[20] = true;
        let settled = Score::of(&position.owners(&dead), 0);
        assert_eq!(settled.black, 10);
        assert_eq!(settled.white, 13);
    }

    #[test]
    fn a_point_both_sides_touch_counts_for_neither() {
        let position = board(&["x.o", "x.o", "x.o"]);
        let score = Score::of(&position.owners(&[false; 9]), 0);
        assert_eq!((score.black, score.white), (3, 3));
        assert_eq!(score.words(), "A draw");
    }

    #[test]
    fn handicap_stones_are_blacks_and_white_plays_first() {
        for (lines, most) in [(9, 5), (13, 9), (19, 9)] {
            assert_eq!(most_handicap(lines), most);
            for stones in 2..=most {
                let game = Game::new(lines, stones);
                assert_eq!(game.board().stones(Stone::Black), stones);
                assert_eq!(game.turn(), Stone::White);
                assert_eq!(game.handicap(), stones);
            }
        }
        assert_eq!(Game::new(19, 0).turn(), Stone::Black);
        // Four stones are the four corner points of a full board.
        let mut corners = handicap_points(19, 4);
        corners.sort_unstable();
        assert_eq!(corners, [60, 72, 288, 300]);
    }

    #[test]
    fn a_handicap_stands_when_every_move_is_taken_back() {
        let mut game = Game::new(9, 3);
        game.play(Move::Play(0)).expect("White plays");
        game.take_back(1);
        assert_eq!(game, Game::new(9, 3));
    }

    #[test]
    fn white_is_given_a_point_for_each_handicap_stone() {
        assert_eq!(halves(Counting::Area.komi_halves(0)), "7.5");
        assert_eq!(halves(Counting::Area.komi_halves(2)), "2.5");
        assert_eq!(halves(Counting::Area.komi_halves(9)), "9.5");
        assert_eq!(halves(6), "3");
    }

    #[test]
    fn letters_name_points_as_game_records_do() {
        assert_eq!(letters(0, 19), "aa");
        assert_eq!(letters(18, 19), "sa");
        assert_eq!(from_letters("sa", 19), Some(18));
        assert_eq!(from_letters("as", 19), Some(342));
        for wrong in ["", "a", "tt", "A1", "aaa"] {
            assert_eq!(from_letters(wrong, 19), None, "{wrong}");
        }
    }

    #[test]
    fn a_recorded_move_is_shown_even_when_these_rules_refuse_it() {
        let mut position = board(&[".x.", "x..", "..."]);
        position.place_as_recorded(0, Stone::White);
        assert_eq!(position.at(0), None);
        position.place_as_recorded(1, Stone::White);
        assert_eq!(position.at(1), Some(Stone::White));
        position.place_as_recorded(99, Stone::White);
    }

    #[test]
    fn territory_counts_empty_points_and_prisoners() {
        // Black takes a stone, then holds the left of a small board while
        // White has a dead stone in there.
        let mut game = Game::new(5, 0);
        for point in [2, 1, 6, 3, 0, 8, 7, 13, 12, 18, 17, 23, 22, 10] {
            game.play(Move::Play(point)).expect("legal");
        }
        assert_eq!(game.taken(), [1, 0]);
        let mut dead = vec![false; 25];
        dead[10] = true;
        // Black has 8 empty points, one of them under the dead stone, and
        // two prisoners. White has 5.
        let score = game.score(&dead, Counting::Territory, 0);
        assert_eq!((score.black, score.white), (10, 5));
        let score = game.score(&dead, Counting::Area, 0);
        assert_eq!((score.black, score.white), (15, 10));
        game.take_back(11);
        assert_eq!(game.taken(), [0, 0]);
    }

    #[test]
    fn a_ko_is_pointed_out_only_while_it_holds() {
        let mut game = Game::new(5, 0);
        for point in [6, 7, 10, 13, 16, 17, 12, 11] {
            game.play(Move::Play(point)).expect("legal");
        }
        assert_eq!(game.ko(), Some(12));
        game.play(Move::Play(0)).expect("elsewhere");
        assert_eq!(game.ko(), None);
    }
}
