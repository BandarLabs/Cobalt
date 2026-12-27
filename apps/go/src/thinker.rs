//! The computer player: a search guided by random games, a few at a time.
//!
//! An app here may not start a thread, and a reader that stops answering for
//! ten seconds looks broken. So the search is a value that can be fed a few
//! games, put down and picked up again, and the app feeds it between taps.
//!
//! It knows a few things before it starts: how to tell a ladder that works
//! from one that does not, which shapes are worth playing, and that the
//! corners come before the sides. Everything else comes out of the games.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "counts of games stay far below a million, and board numbers below 441"
)]

use crate::playout::{number, Chance, Manner, Playout};
use crate::rules::{Board, Game, Move, Stone};

/// How strong the computer is asked to be.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Level {
    #[default]
    Easy,
    Medium,
    Hard,
}

impl Level {
    pub const ALL: [Self; 3] = [Self::Easy, Self::Medium, Self::Hard];

    #[must_use]
    pub const fn action(self) -> &'static str {
        match self {
            Self::Easy => "easy",
            Self::Medium => "medium",
            Self::Hard => "hard",
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
        }
    }

    /// How many random games it plays before it answers. On a slow reader the
    /// clock stops it first.
    pub const fn games(self) -> u32 {
        match self {
            Self::Easy => 300,
            Self::Medium => 1_200,
            Self::Hard => 8_000,
        }
    }

    pub const fn manner(self) -> Manner {
        match self {
            Self::Easy => Manner::Plain,
            Self::Medium | Self::Hard => Manner::Careful,
        }
    }
}

/// How many random games decide which stones look dead.
pub const COUNTING_GAMES: u32 = 160;

/// Nodes hold thirty-two bytes each, so this is under three megabytes.
const MOST_NODES: usize = 90_000;
impl Level {
    /// The longest it thinks about a move, whatever the reader.
    pub const fn seconds(self) -> u64 {
        match self {
            Self::Easy => 4,
            Self::Medium => 8,
            Self::Hard => 14,
        }
    }
}

/// A position is only looked into once it has been reached this often.
const OPEN_AFTER: u32 = 6;
/// How many games the early guess, from any game in which the move was
/// played at all, is worth beside real results.
const GUESS_WEIGHT: f32 = 700.0;
/// The same for the careful player, whose games are worth more.
const CAREFUL_WEIGHT: f32 = 2_500.0;
/// How many boards may be looked at to read one ladder.
const LADDER_BOARDS: usize = 160;

#[derive(Clone, Copy, Debug)]
struct Node {
    at: u16,
    children: u16,
    first: u32,
    games: f32,
    won: f32,
    guess_games: f32,
    guess_won: f32,
    /// What the move looked like before any game had tried it, as games it
    /// might have been in and might have won.
    seemed: f32,
    seemed_good: f32,
}

impl Node {
    const fn new(at: usize, guess_games: f32, guess_won: f32) -> Self {
        Self {
            at: at as u16,
            children: 0,
            first: 0,
            games: 0.0,
            won: 0.0,
            guess_games,
            guess_won,
            seemed: 0.0,
            seemed_good: 0.0,
        }
    }

    /// Adds `games` more that this move looks as if it would win, or lose.
    fn seem(&mut self, games: f32, good: bool) {
        self.seemed += games;
        if good {
            self.seemed_good += games;
        }
    }

    fn worth(&self, manner: Manner) -> f32 {
        if manner == Manner::Careful {
            let games = self.games + self.seemed;
            let real = (self.won + self.seemed_good) / games.max(1.0);
            if self.guess_games == 0.0 {
                return real;
            }
            let guess = self.guess_won / self.guess_games;
            let lean = self.guess_games
                / (self.guess_games + games + games * self.guess_games / CAREFUL_WEIGHT);
            return lean * guess + (1.0 - lean) * real;
        }
        let real = if self.games > 0.0 {
            self.won / self.games
        } else {
            0.5
        };
        let guess = if self.guess_games > 0.0 {
            self.guess_won / self.guess_games
        } else {
            0.5
        };
        let lean = (GUESS_WEIGHT / (3.0 * self.games + GUESS_WEIGHT)).sqrt();
        lean * guess + (1.0 - lean) * real
    }
}

/// What the computer decided.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    Play(usize),
    Pass,
    Resign,
}

pub struct Thinker {
    limit: u32,
    manner: Manner,
    start: Playout,
    lines: usize,
    side: Stone,
    /// White's points for playing second, in half points.
    komi_halves: i32,
    /// Moves so far, for not giving up in the opening.
    played: usize,
    opponent_passed: bool,
    nodes: Vec<Node>,
    chance: Chance,
    games: u32,
    held: Held,
}

/// Who held each point at the end of the random games.
struct Held {
    black: Vec<u32>,
    games: u32,
}

impl Held {
    fn new(points: usize) -> Self {
        Self {
            black: vec![0; points],
            games: 0,
        }
    }

    fn add(&mut self, end: &Playout) {
        for (point, black) in self.black.iter_mut().enumerate() {
            *black += u32::from(end.holder(end.inside(point)) == 1);
        }
        self.games += 1;
    }

    /// How often `side` held a point, from none of the time to all of it.
    fn share(&self, point: usize, side: Stone) -> f32 {
        let black = self.black[point] as f32 / self.games.max(1) as f32;
        match side {
            Stone::Black => black,
            Stone::White => 1.0 - black,
        }
    }

    /// How many points Black is ahead by, each point shared out as often as
    /// each side held it.
    fn likely(&self, komi_halves: i32) -> f32 {
        let points = 0..self.black.len();
        let shares = points.map(|point| 2.0 * self.share(point, Stone::Black) - 1.0);
        shares.sum::<f32>() - komi_halves as f32 / 2.0
    }

    /// How far Black is ahead in half points, giving each point to whoever
    /// held it more often.
    fn lead(&self, komi_halves: i32) -> i32 {
        let black = self
            .black
            .iter()
            .filter(|&&black| black * 2 > self.games)
            .count();
        let black = i32::try_from(black).unwrap_or(0);
        let points = i32::try_from(self.black.len()).unwrap_or(0);
        2 * (2 * black - points) - komi_halves
    }
}

/// A guess at how far Black is ahead, in points, from `count` random games.
pub fn lead(board: &Board, turn: Stone, komi_halves: i32, count: u32, seed: u64) -> f32 {
    let start = Playout::new(board);
    let mut chance = Chance::new(seed);
    let mut held = Held::new(board.size());
    let mut turn = number(turn);
    for _ in 0..count {
        let mut game = start.clone();
        game.finish(turn, Manner::Careful, &mut chance, |_, _| {});
        turn = 3 - turn;
        held.add(&game);
    }
    held.likely(komi_halves)
}

impl Thinker {
    pub fn new(game: &Game, komi_halves: i32, level: Level, seed: u64) -> Self {
        let mut start = Playout::new(game.board());
        if let Some(last) = game.last_stone() {
            start.set_last(start.inside(last));
        }
        let mut thinker = Self {
            limit: level.games(),
            manner: level.manner(),
            start,
            lines: game.board().lines(),
            side: game.turn(),
            komi_halves,
            played: game.moves().len(),
            opponent_passed: game.moves().last() == Some(&Move::Pass),
            nodes: vec![Node::new(0, 0.0, 0.0)],
            chance: Chance::new(seed),
            games: 0,
            held: Held::new(game.board().size()),
        };
        // The game's own rules decide what may be played now, so that a
        // repeat the quick board does not know about is never chosen.
        let open: Vec<usize> = (0..game.board().size())
            .filter(|&point| game.allows(point).is_ok())
            .map(|point| thinker.start.inside(point))
            .collect();
        thinker.open(0, &thinker.start.clone(), number(thinker.side), Some(&open));
        thinker
    }

    pub fn done(&self) -> bool {
        self.games >= self.limit || self.nodes[0].children == 0
    }

    /// Plays `count` more random games.
    pub fn think(&mut self, count: u32) {
        for _ in 0..count {
            if self.done() {
                return;
            }
            self.one_game();
        }
    }

    /// Adds the moves worth looking at from here.
    fn open(&mut self, node: usize, board: &Playout, colour: u8, only: Option<&[usize]>) {
        if self.nodes.len() + board.empties() > MOST_NODES {
            return;
        }
        let first = self.nodes.len();
        for index in 0..board.empties() {
            let at = board.empty_at(index);
            if board.own_eye(at, colour) {
                continue;
            }
            let open = only.map_or_else(|| board.legal(at, colour), |list| list.contains(&at));
            if open {
                self.nodes.push(match self.manner {
                    Manner::Plain => {
                        let (games, won) = self.first_guess(board, at);
                        Node::new(at, games, won)
                    }
                    Manner::Careful => self.first_look(board, at, colour),
                });
            }
        }
        if self.manner == Manner::Careful {
            self.look_at_danger(board, colour, first, only.is_some());
        }
        self.nodes[node].first = first as u32;
        self.nodes[node].children = (self.nodes.len() - first) as u16;
    }

    /// How far a point is from the nearest edge.
    fn edge_distance(&self, point: usize) -> usize {
        let lines = self.lines;
        let (column, row) = (point % lines, point / lines);
        column.min(row).min(lines - 1 - column).min(lines - 1 - row)
    }

    fn apart(&self, one: usize, other: usize) -> usize {
        let lines = self.lines;
        (one % lines).abs_diff(other % lines) + (one / lines).abs_diff(other / lines)
    }

    /// What a move looks like before any game has tried it: near the last
    /// move is likelier to matter, and the bare edge hardly ever is.
    fn first_guess(&self, board: &Playout, at: usize) -> (f32, f32) {
        let point = board.outside(at);
        let mut won = 5.0;
        if board.last() != 0 && self.apart(point, board.outside(board.last())) <= 2 {
            won += 1.5;
        }
        let alone = board.alone(at);
        match self.edge_distance(point) {
            0 if alone => won -= 3.5,
            0 => won -= 1.0,
            1 if alone => won -= 1.5,
            _ => {}
        }
        (10.0, won)
    }

    /// The same for the careful player, who also knows shapes, does not put
    /// stones where they will be taken, and starts in the corners.
    fn first_look(&self, board: &Playout, at: usize, colour: u8) -> Node {
        let point = board.outside(at);
        let mut node = Node::new(at, 0.0, 0.0);
        node.seemed = 10.0;
        node.seemed_good = 5.0;
        if board.last() != 0 {
            match self.apart(point, board.outside(board.last())) {
                0..=2 => node.seem(14.0, true),
                3 => node.seem(8.0, true),
                4 => node.seem(4.0, true),
                _ => {}
            }
        }
        if board.shaped(at) {
            node.seem(10.0, true);
        }
        if board.exposed(at, colour).is_some() {
            node.seem(12.0, false);
        }
        let edge = self.edge_distance(point);
        if self.empty_around(board, point) {
            match edge {
                0 | 1 => node.seem(12.0, false),
                2 => node.seem(8.0, true),
                3 if self.lines > 9 => node.seem(8.0, true),
                _ => {}
            }
            // Corners first, then the sides: the edge does half the work of
            // holding a corner.
            let (column, row) = (point % self.lines, point / self.lines);
            let near = |along: usize| along.min(self.lines - 1 - along);
            if self.lines > 9 && near(column) <= 4 && near(row) <= 4 && edge >= 2 {
                node.seem(12.0, true);
            }
        }
        node
    }

    /// Whether nothing stands within three steps of a point.
    fn empty_around(&self, board: &Playout, point: usize) -> bool {
        let lines = self.lines;
        let (column, row) = (point % lines, point / lines);
        (row.saturating_sub(3)..(row + 4).min(lines)).all(|there| {
            let left = 3 - there.abs_diff(row);
            (column.saturating_sub(left)..(column + left + 1).min(lines))
                .all(|across| board.colour_at(board.inside(there * lines + across)) == 0)
        })
    }

    /// Reads out every chain with one or two liberties, and marks the moves
    /// that take one, save one, or are wasted on one that is lost.
    fn look_at_danger(&mut self, board: &Playout, colour: u8, first: usize, whole: bool) {
        let mut met: Vec<usize> = Vec::new();
        let mark = |nodes: &mut Vec<Node>, at: usize, games: f32, good: bool| {
            if let Some(node) = nodes[first..]
                .iter_mut()
                .find(|node| node.at as usize == at)
            {
                node.seem(games, good);
            }
        };
        let last = board.last();
        for point in 0..self.held.black.len() {
            let at = board.inside(point);
            let there = board.colour_at(at);
            if there == 0 || met.contains(&board.head_of(at)) {
                continue;
            }
            // Away from the root, only what the last move touched.
            if !whole && (last == 0 || self.apart(point, board.outside(last)) > 2) {
                continue;
            }
            met.push(board.head_of(at));
            let (liberties, count) = board.liberties::<3>(at);
            if count > 2 {
                continue;
            }
            let weight = (board.length(at) as f32).mul_add(6.0, 8.0).min(50.0);
            let mut budget = LADDER_BOARDS;
            match (there == colour, count) {
                // Ours, and about to be taken.
                (true, 1) => {
                    if let Some(taking) = board.rescue(at) {
                        mark(&mut self.nodes, taking, weight, true);
                    }
                    let mut next = board.clone();
                    if board.legal(liberties[0], colour) {
                        next.play(liberties[0], colour);
                        let saved = next.liberties::<3>(at).1;
                        let gone =
                            saved < 2 || (saved == 2 && next.ladder(at, &mut budget).is_some());
                        mark(&mut self.nodes, liberties[0], weight, !gone);
                    }
                }
                // Ours, and caught in a ladder if nothing is done.
                (true, 2) => {
                    if board.ladder(at, &mut budget).is_some() {
                        for liberty in &liberties[..2] {
                            if board.legal(*liberty, colour) {
                                let mut next = board.clone();
                                next.play(*liberty, colour);
                                let good = next.liberties::<3>(at).1 > 2
                                    || next.ladder(at, &mut budget).is_none();
                                mark(&mut self.nodes, *liberty, weight / 2.0, good);
                            }
                        }
                        if let Some(taking) = board.rescue(at) {
                            mark(&mut self.nodes, taking, weight / 2.0, true);
                        }
                    }
                }
                // Theirs, and there to be taken now.
                (false, 1) => mark(&mut self.nodes, liberties[0], weight, true),
                (false, _) => {
                    if let Some(start) = board.ladder(at, &mut budget) {
                        mark(&mut self.nodes, start, weight / 2.0, true);
                    } else {
                        // Driving a chain out of a ladder that does not work
                        // only makes it stronger.
                        for liberty in &liberties[..2] {
                            mark(&mut self.nodes, *liberty, 4.0, false);
                        }
                    }
                }
                (true, _) => {}
            }
        }
    }

    fn one_game(&mut self) {
        let mut board = self.start.clone();
        let mut colour = number(self.side);
        let mut path = vec![0_usize];
        // Which side played on each point first in this game, for the guesses.
        let mut taken = [0_u8; 441];
        let mut node = 0;
        while self.nodes[node].children > 0 {
            let Some(best) = self.best_child(node, &board, colour) else {
                break;
            };
            let at = self.nodes[best].at as usize;
            if taken[at] == 0 {
                taken[at] = colour;
            }
            board.play(at, colour);
            colour = 3 - colour;
            path.push(best);
            node = best;
        }
        if self.nodes[node].games >= OPEN_AFTER as f32 && self.nodes[node].children == 0 {
            self.open(node, &board, colour, None);
        }
        board.finish(colour, self.manner, &mut self.chance, |at, colour| {
            if taken[at] == 0 {
                taken[at] = colour;
            }
        });
        self.held.add(&board);
        self.games += 1;

        let black = (0..self.held.black.len())
            .filter(|&point| board.holder(board.inside(point)) == 1)
            .count() as f32;
        let points = self.held.black.len() as f32;
        let margin = 2.0 * black - points - self.komi_halves as f32 / 2.0;
        // Mostly whether Black won, and a little by how much, so that the
        // computer still plays sensibly in a game that is already decided.
        let by_how_much = 0.02 * (1.0 + (margin / points).clamp(-1.0, 1.0));
        let black_won = by_how_much + if margin > 0.0 { 0.96 } else { 0.0 };
        let result = |colour: u8| {
            if colour == 1 {
                black_won
            } else {
                1.0 - black_won
            }
        };

        let mut mover = number(self.side);
        for (depth, &node) in path.iter().enumerate() {
            if depth > 0 {
                let entry = &mut self.nodes[node];
                entry.games += 1.0;
                entry.won += result(mover);
                mover = 3 - mover;
            } else {
                self.nodes[node].games += 1.0;
            }
            // `mover` is now the side choosing among this node's children.
            let (first, children) = (
                self.nodes[node].first as usize,
                self.nodes[node].children as usize,
            );
            for child in &mut self.nodes[first..first + children] {
                if taken[child.at as usize] == mover {
                    child.guess_games += 1.0;
                    child.guess_won += result(mover);
                }
            }
        }
    }

    fn best_child(&self, node: usize, board: &Playout, colour: u8) -> Option<usize> {
        let (first, children) = (
            self.nodes[node].first as usize,
            self.nodes[node].children as usize,
        );
        let mut best = None;
        let mut most = f32::MIN;
        for index in first..first + children {
            let child = &self.nodes[index];
            let worth = child.worth(self.manner);
            // A ko can close a point that was open when the node was made.
            if worth > most && board.legal(child.at as usize, colour) {
                most = worth;
                best = Some(index);
            }
        }
        best
    }

    /// The best point, for somebody who asked to be shown one.
    #[must_use]
    pub fn advice(&self) -> Option<usize> {
        match self.answer() {
            Answer::Play(point) => Some(point),
            Answer::Pass | Answer::Resign => None,
        }
    }

    /// The move the games point to.
    pub fn answer(&self) -> Answer {
        let lead = self.held.lead(self.komi_halves);
        let ahead = match self.side {
            Stone::Black => lead > 0,
            Stone::White => lead < 0,
        };
        // An opponent who passes is offering to count. Take the offer when
        // the count is good, and play on when it is not.
        if self.opponent_passed && self.games > 0 && ahead {
            return Answer::Pass;
        }
        let root = &self.nodes[0];
        let children =
            &self.nodes[root.first as usize..root.first as usize + root.children as usize];
        let Some(best) = children
            .iter()
            .max_by(|one, other| one.games.total_cmp(&other.games))
        else {
            return Answer::Pass;
        };
        let point = self.start.outside(best.at as usize);
        let chance = if best.games > 0.0 {
            best.won / best.games
        } else {
            0.5
        };
        if self.played >= self.held.black.len() / 3 && chance < 0.03 {
            return Answer::Resign;
        }
        // Nothing left to win: every game gave this point to the same side,
        // so a stone there changes nothing.
        let mine = self.held.share(point, self.side);
        if !(0.03..=0.97).contains(&mine) && self.settled() {
            return Answer::Pass;
        }
        Answer::Play(point)
    }

    /// Whether no empty point is still in doubt.
    fn settled(&self) -> bool {
        (0..self.start.empties()).all(|index| {
            let point = self.start.outside(self.start.empty_at(index));
            !(0.08..=0.92).contains(&self.held.share(point, Stone::Black))
        })
    }
}

/// Works out which stones look dead when a game stops, for the owner to
/// correct. Random games settle most fights the way they would really go, and
/// get some wrong, so what this finds is only ever a suggestion.
pub struct Undertaker {
    start: Playout,
    turn: u8,
    chance: Chance,
    held: Held,
}

impl Undertaker {
    pub fn new(game: &Game, seed: u64) -> Self {
        Self {
            start: Playout::new(game.board()),
            turn: number(game.turn()),
            chance: Chance::new(seed),
            held: Held::new(game.board().size()),
        }
    }

    pub const fn done(&self) -> bool {
        self.held.games >= COUNTING_GAMES
    }

    pub fn think(&mut self, count: u32) {
        for _ in 0..count {
            if self.done() {
                return;
            }
            let mut board = self.start.clone();
            board.finish(self.turn, Manner::Careful, &mut self.chance, |_, _| {});
            // Turn about, so that neither side is favoured by going first.
            self.turn = 3 - self.turn;
            self.held.add(&board);
        }
    }

    /// Whose each point looks like becoming, leaving out those in doubt, and
    /// how many points Black is ahead by, with those counted for what they are
    /// likely to be worth.
    #[must_use]
    pub fn estimate(&self, komi_halves: i32) -> (Vec<Option<Stone>>, f32) {
        let points = 0..self.held.black.len();
        let owners = points
            .map(|point| {
                let black = self.held.share(point, Stone::Black);
                if black > 0.75 {
                    Some(Stone::Black)
                } else if black < 0.25 {
                    Some(Stone::White)
                } else {
                    None
                }
            })
            .collect();
        (owners, self.held.likely(komi_halves))
    }

    /// The chains the other side ended up holding four times in five.
    pub fn dead(&self, board: &Board) -> Vec<bool> {
        let mut dead = vec![false; board.size()];
        let mut met = vec![false; board.size()];
        for point in 0..board.size() {
            let Some(stone) = board.at(point) else {
                continue;
            };
            if met[point] {
                continue;
            }
            let (stones, _) = board.chain(point);
            let kept: f32 = stones
                .iter()
                .map(|&stone_at| self.held.share(stone_at, stone))
                .sum();
            let gone = kept / (stones.len() as f32) < 0.2;
            for stone_at in stones {
                met[stone_at] = true;
                dead[stone_at] = gone;
            }
        }
        dead
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Counting, KOMI_HALVES};

    fn position(rows: &[&str], first: Stone) -> Game {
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
        Game::from_position(board, first)
    }

    fn answer(game: &Game, komi: i32) -> Answer {
        let mut thinker = Thinker::new(game, komi, Level::Hard, 42);
        while !thinker.done() {
            thinker.think(50);
        }
        thinker.answer()
    }

    #[test]
    fn the_computer_wins_a_race_it_is_one_move_ahead_in() {
        // White's two chains and the black one between them all have one
        // liberty left. Whoever plays first takes everything.
        let game = position(
            &[
                ".........",
                ".........",
                ".........",
                ".........",
                "..xoxox..",
                "..xoxox..",
                "..xoxox..",
                "..xoxox..",
                "..xoxox..",
            ],
            Stone::White,
        );
        assert_eq!(answer(&game, KOMI_HALVES), Answer::Play(31));
    }

    #[test]
    fn the_search_can_be_stopped_after_any_game_and_picked_up_again() {
        let game = Game::new(9, 0);
        let mut whole = Thinker::new(&game, KOMI_HALVES, Level::Hard, 7);
        whole.think(120);
        let mut parts = Thinker::new(&game, KOMI_HALVES, Level::Hard, 7);
        for _ in 0..40 {
            parts.think(3);
        }
        assert_eq!(whole.answer(), parts.answer());
        assert_eq!(whole.games, 120);
        assert!(!whole.done());
    }

    #[test]
    fn the_computer_never_answers_with_a_move_the_rules_refuse() {
        let mut game = Game::new(5, 0);
        for turn in 0..40 {
            let mut thinker = Thinker::new(&game, 0, Level::Medium, turn);
            thinker.think(60);
            let choice = match thinker.answer() {
                Answer::Play(point) => Move::Play(point),
                Answer::Pass | Answer::Resign => Move::Pass,
            };
            assert_eq!(game.play(choice), Ok(()));
            if game.stopped() {
                return;
            }
        }
    }

    #[test]
    fn a_pass_is_answered_with_a_pass_when_the_computer_is_ahead() {
        let mut game = position(
            &[
                "oo.ox.xxx",
                "oo.ox.xxx",
                "oo.ox.xxx",
                "oo.ox.xxx",
                "oo.ox.xxx",
                "oo.ox.xxx",
                "oo.ox.xxx",
                "oo.ox.xxx",
                "oo.ox.xxx",
            ],
            Stone::White,
        );
        game.play(Move::Pass).expect("White passes");
        assert_eq!(answer(&game, KOMI_HALVES), Answer::Pass);
    }

    #[test]
    fn a_lone_stone_inside_a_living_wall_is_found_dead_and_the_wall_is_not() {
        let game = position(
            &[
                ".ox.xo...",
                "..x.xo...",
                "xxxxxo...",
                "oooooo...",
                ".........",
                ".........",
                ".........",
                ".........",
                ".........",
            ],
            Stone::Black,
        );
        let mut undertaker = Undertaker::new(&game, 3);
        while !undertaker.done() {
            undertaker.think(10);
        }
        let dead = undertaker.dead(game.board());
        assert!(dead[1], "the stone in Black's corner");
        assert!(!dead[2], "Black's wall");
        assert!(!dead[27], "White's wall");
    }

    /// Plays whole games between two players that get the same time, and says
    /// how many the first one won.
    fn matched(
        lines: usize,
        games: u64,
        players: [(Manner, u32); 2],
        seed: u64,
    ) -> (u32, [f64; 2]) {
        let mut won = 0;
        let mut spent = [0.0; 2];
        for number in 0..games {
            let mut game = Game::new(lines, 0);
            // Each has Black in half the games.
            let black = usize::from(number % 2 == 1);
            let mut loser = None;
            while !game.stopped() && game.moves().len() < lines * lines * 2 {
                let who = if game.turn() == Stone::Black {
                    black
                } else {
                    1 - black
                };
                let (manner, limit) = players[who];
                let begun = std::time::Instant::now();
                let level = if manner == Manner::Plain {
                    Level::Easy
                } else {
                    Level::Hard
                };
                let turn = seed + number * 1_000 + game.moves().len() as u64;
                let mut thinker = Thinker::new(&game, KOMI_HALVES, level, turn);
                thinker.limit = limit;
                thinker.think(limit);
                spent[who] += begun.elapsed().as_secs_f64();
                match thinker.answer() {
                    Answer::Play(point) => game.play(Move::Play(point)).expect("legal"),
                    Answer::Pass => game.play(Move::Pass).expect("a pass"),
                    Answer::Resign => {
                        loser = Some(who);
                        break;
                    }
                }
            }
            let loser = loser.unwrap_or_else(|| {
                let mut undertaker = Undertaker::new(&game, number);
                undertaker.think(COUNTING_GAMES);
                let score = game.score(&undertaker.dead(game.board()), Counting::Area, KOMI_HALVES);
                if score.lead() > 0 {
                    1 - black
                } else {
                    black
                }
            });
            won += u32::from(loser == 1);
        }
        (won, spent)
    }

    /// Not a check but a measurement, for the figures in the README. It takes
    /// minutes. `GO_MATCH` is "lines games first-limit second-limit seed".
    #[test]
    #[ignore = "a measurement that takes minutes"]
    fn how_often_the_careful_player_beats_the_plain_one() {
        let text = std::env::var("GO_MATCH").unwrap_or_else(|_| "9 20 300 600 1".to_owned());
        let parts: Vec<u32> = text
            .split(' ')
            .map(|part| part.parse().expect("a number"))
            .collect();
        let players = [(Manner::Careful, parts[2]), (Manner::Plain, parts[3])];
        let begun = std::time::Instant::now();
        let (won, spent) = matched(
            parts[0] as usize,
            u64::from(parts[1]),
            players,
            u64::from(parts[4]),
        );
        println!(
            "MATCH {text}: careful won {won} of {}, seconds {spent:.1?}, {:.0?}",
            parts[1],
            begun.elapsed()
        );
    }
}
