//! Problems with a proved answer, and one person's attempt at one of them.
//!
//! The answers were worked out beforehand by the scripts in `tools`, which
//! proved each verdict in the file by search. The app looks a move up; it
//! never judges one itself.

use crate::draw::Window;
use crate::rules::{from_letters, Board, Stone, MAX_LINES};

const FILE: &str = include_str!("../assets/problems.txt");
/// Capturing problems out of the old games.
const TACTICS: &str = include_str!("../assets/tactics.txt");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Goal {
    /// Black's stones must be saved.
    Live,
    /// White's stones must all be captured.
    Kill,
    /// The marked white stones must be captured, whatever White does.
    Catch,
    /// The marked black stones must get away.
    Save,
}

impl Goal {
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Live => "Black to play and live",
            Self::Kill => "Black to play and kill",
            Self::Catch => "Capture the marked stones",
            Self::Save => "Save the marked stones",
        }
    }

    const fn reached(self) -> &'static str {
        match self {
            Self::Live => "Black lives",
            Self::Kill => "White is dead",
            Self::Catch => "They cannot get away",
            Self::Save => "They get away",
        }
    }

    const fn missed(self) -> &'static str {
        match self {
            Self::Live => "Black dies",
            Self::Kill => "White lives",
            Self::Catch => "They get away",
            Self::Save => "They are captured",
        }
    }
}

/// The lists the problems come in. The last two are old books, which have
/// no answers in them and belong to [`crate::books`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Set {
    Catch,
    Save,
    Live,
    Kill,
    Xuanxuan,
    Gokyo,
}

impl Set {
    pub const ALL: [Self; 6] = [
        Self::Catch,
        Self::Save,
        Self::Live,
        Self::Kill,
        Self::Xuanxuan,
        Self::Gokyo,
    ];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Catch => "Capture",
            Self::Save => "Escape",
            Self::Live => "Black to live",
            Self::Kill => "Black to kill",
            Self::Xuanxuan => "Xuanxuan Qijing",
            Self::Gokyo => "Gokyo Shumyo",
        }
    }

    /// What has to be known about a book before opening it.
    #[must_use]
    pub const fn about(self) -> &'static str {
        match self {
            Self::Xuanxuan => "1347. No answers",
            Self::Gokyo => "1822. No answers",
            _ => "",
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Catch => "catch",
            Self::Save => "save",
            Self::Live => "live",
            Self::Kill => "kill",
            Self::Xuanxuan => "xuanxuan",
            Self::Gokyo => "gokyo",
        }
    }

    /// Whether this is one of the old books.
    #[must_use]
    pub const fn is_book(self) -> bool {
        matches!(self, Self::Xuanxuan | Self::Gokyo)
    }
}

/// What comes of a move, proved.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Verdict {
    /// It wins. The other side's best try and the position it leads to, or
    /// nothing when there is no answer left to find.
    Right(Option<(usize, usize)>),
    /// It loses, and this is how, starting with White.
    Wrong(Vec<usize>),
    /// It wins only through a ko.
    Ko,
}

type Tries = Vec<(Option<usize>, Verdict)>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Problem {
    pub id: &'static str,
    pub goal: Goal,
    pub window: Window,
    pub board: Board,
    /// The stones it is about, when it is not about all of them.
    pub targets: Vec<usize>,
    /// The game it comes from and the move it comes after.
    pub from: Option<(&'static str, usize)>,
    nodes: Vec<Tries>,
}

impl Problem {
    #[must_use]
    pub const fn set(&self) -> Set {
        match self.goal {
            Goal::Live => Set::Live,
            Goal::Kill => Set::Kill,
            Goal::Catch => Set::Catch,
            Goal::Save => Set::Save,
        }
    }
}

/// Every problem in the app, in order.
#[must_use]
pub fn all() -> Vec<Problem> {
    // The file is part of the app and a test reads it all, so a problem that
    // could not be read here would never have shipped.
    let mut problems = parse(TACTICS).unwrap_or_default();
    problems.extend(parse(FILE).unwrap_or_default());
    problems
}

fn parse(text: &'static str) -> Result<Vec<Problem>, String> {
    text.split("\n\n")
        .map(str::trim)
        .filter(|block| !block.is_empty() && !block.starts_with('#'))
        .map(|block| problem(block).ok_or_else(|| block.to_owned()))
        .collect()
}

fn problem(block: &'static str) -> Option<Problem> {
    let mut lines = block.lines();
    let (id, goal) = lines.next()?.split_once(' ')?;
    let goal = match goal {
        "live" => Goal::Live,
        "kill" => Goal::Kill,
        "catch" => Goal::Catch,
        "save" => Goal::Save,
        _ => return None,
    };
    let mut view = lines.next()?.split(' ').map(str::parse::<usize>);
    let mut next = || view.next().and_then(Result::ok);
    let window = Window {
        lines: MAX_LINES,
        left: next()?,
        top: next()?,
        columns: next()?,
        rows: next()?,
    };
    let mut board = Board::new(MAX_LINES);
    for stone in [Stone::Black, Stone::White] {
        for point in points(lines.next()?.strip_prefix(match stone {
            Stone::Black => "black ",
            Stone::White => "white ",
        })?)? {
            board.set(point, Some(stone));
        }
    }
    let mut lines = lines.peekable();
    let (mut targets, mut from) = (Vec::new(), None);
    if let Some(about) = lines.next_if(|line| line.starts_with("about ")) {
        let mut words = about.split(' ').skip(1);
        targets = board.chain(*points(words.next()?)?.first()?).0;
        from = Some((words.next()?, words.next()?.parse().ok()?));
    }
    let nodes = lines.map(tries).collect::<Option<Vec<_>>>()?;
    let whole = nodes.iter().flatten().all(|(_, verdict)| match verdict {
        Verdict::Right(Some((_, next))) => *next < nodes.len(),
        _ => true,
    });
    (whole && !nodes.is_empty()).then_some(Problem {
        id,
        goal,
        window,
        board,
        targets,
        from,
        nodes,
    })
}

fn points(text: &str) -> Option<Vec<usize>> {
    if text.len() % 2 != 0 || !text.is_ascii() {
        return None;
    }
    (0..text.len() / 2)
        .map(|index| from_letters(&text[index * 2..index * 2 + 2], MAX_LINES))
        .collect()
}

fn tries(line: &str) -> Option<Tries> {
    line.split(' ')
        .map(|text| {
            if !text.is_ascii() || text.len() < 3 {
                return None;
            }
            let at = match &text[1..3] {
                ".." => None,
                letters => Some(from_letters(letters, MAX_LINES)?),
            };
            let rest = &text[3..];
            let verdict = match &text[..1] {
                "+" if rest.is_empty() => Verdict::Right(None),
                "+" if rest.len() > 2 => Verdict::Right(Some((
                    from_letters(&rest[..2], MAX_LINES)?,
                    rest[2..].parse().ok()?,
                ))),
                "-" => Verdict::Wrong(points(rest)?),
                "~" => Verdict::Ko,
                _ => return None,
            };
            Some((at, verdict))
        })
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum State {
    Playing,
    Solved,
    /// A losing move, and the moves that show it.
    Lost(usize, Vec<usize>),
    Ko(usize),
    /// The answer, asked for.
    Shown(Vec<usize>),
}

/// A problem being worked on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attempt {
    /// Which problem, counted through [`all`].
    pub index: usize,
    /// Black's right moves so far.
    trail: Vec<usize>,
    node: usize,
    board: Board,
    /// White's last answer.
    answered: Option<usize>,
    state: State,
}

/// What the board shows: the stones, the last one played, and the numbers on
/// a line of play.
pub struct Shown {
    pub board: Board,
    pub last: Option<usize>,
    pub labels: Vec<(usize, String)>,
}

impl Attempt {
    #[must_use]
    pub fn new(index: usize, problem: &Problem) -> Self {
        Self {
            index,
            trail: Vec::new(),
            node: 0,
            board: problem.board.clone(),
            answered: None,
            state: State::Playing,
        }
    }

    /// Goes back to where a saved attempt had got to, as far as its moves
    /// still make sense.
    #[must_use]
    pub fn resume(index: usize, problem: &Problem, trail: &[usize]) -> Self {
        let mut attempt = Self::new(index, problem);
        for &point in trail {
            let before = attempt.clone();
            attempt.play(problem, point);
            if !matches!(attempt.state, State::Playing | State::Solved) {
                return before;
            }
        }
        attempt
    }

    #[must_use]
    pub fn trail(&self) -> &[usize] {
        &self.trail
    }

    #[must_use]
    pub fn playing(&self) -> bool {
        self.state == State::Playing
    }

    #[must_use]
    pub fn solved(&self) -> bool {
        self.state == State::Solved
    }

    /// Plays a stone for Black. False when it cannot go there or there is
    /// nothing left to play.
    pub fn play(&mut self, problem: &Problem, point: usize) -> bool {
        if !self.playing() || self.board.at(point).is_some() {
            return false;
        }
        let tries = &problem.nodes[self.node];
        let find = |at| tries.iter().find(|(tried, _)| *tried == at);
        let listed = find(Some(point));
        // A legal move the file does not list is outside the fight, and
        // comes to the same as not playing at all.
        let Some((_, verdict)) = listed.or_else(|| find(None)) else {
            return false;
        };
        let mut next = self.board.clone();
        match next.place(point, Stone::Black) {
            Err(_) => return false,
            // The only capture the file leaves out is one the ko forbids.
            Ok(taken) if listed.is_none() && !taken.is_empty() => return false,
            Ok(_) => {}
        }
        self.state = match verdict.clone() {
            Verdict::Right(reply) => {
                self.board = next;
                self.trail.push(point);
                self.answered = reply.map(|(white, _)| white);
                if let Some((white, node)) = reply {
                    // The search played this very move here, so it is legal;
                    // a test plays every one of them.
                    let _ = self.board.place(white, Stone::White);
                    self.node = node;
                    State::Playing
                } else {
                    State::Solved
                }
            }
            Verdict::Wrong(line) => State::Lost(point, line),
            Verdict::Ko => State::Ko(point),
        };
        true
    }

    /// Whether a stone may be put here at all, for offering it first.
    #[must_use]
    pub fn allows(&self, point: usize) -> bool {
        self.playing() && self.board.clone().place(point, Stone::Black).is_ok()
    }

    /// Takes back the last move, whatever came of it.
    pub fn undo(&mut self, problem: &Problem) -> bool {
        match self.state {
            State::Playing | State::Solved => {
                let mut trail = std::mem::take(&mut self.trail);
                if trail.pop().is_none() {
                    return false;
                }
                *self = Self::resume(self.index, problem, &trail);
            }
            _ => self.state = State::Playing,
        }
        true
    }

    /// Shows the winning moves from here to the end.
    pub fn show(&mut self, problem: &Problem) {
        if self.solved() {
            return;
        }
        let mut line = Vec::new();
        let mut node = self.node;
        // Every answer leads to a new position; the count only guards
        // against a file that says otherwise.
        for _ in 0..problem.nodes.len() {
            let right = problem.nodes[node]
                .iter()
                .find_map(|(at, verdict)| match verdict {
                    Verdict::Right(reply) => at.map(|at| (at, *reply)),
                    _ => None,
                });
            let Some((black, reply)) = right else { break };
            line.push(black);
            let Some((white, next)) = reply else { break };
            line.push(white);
            node = next;
        }
        self.state = State::Shown(line);
    }

    /// The line above the board.
    #[must_use]
    pub fn status(&self, problem: &Problem) -> String {
        let goal = problem.goal;
        match &self.state {
            State::Playing if self.trail.is_empty() => {
                let words = goal.words();
                if problem.targets.len() == 1 {
                    words.replace("stones", "stone")
                } else {
                    words.to_owned()
                }
            }
            State::Playing => "White answers. Black to play".to_owned(),
            State::Solved => format!("Solved. {}", goal.reached()),
            State::Lost(_, line) if line.is_empty() => format!("Too late. {}", goal.missed()),
            State::Lost(..) => format!("{}, as numbered", goal.missed()),
            State::Ko(_) => "That makes a ko. Look for better".to_owned(),
            State::Shown(line) if line.len() < 2 => "The answer is ringed".to_owned(),
            State::Shown(_) => "The answer, as numbered".to_owned(),
        }
    }

    #[must_use]
    pub fn shown(&self) -> Shown {
        let line = match &self.state {
            State::Playing | State::Solved => {
                return Shown {
                    board: self.board.clone(),
                    last: self.answered.or_else(|| self.trail.last().copied()),
                    labels: Vec::new(),
                }
            }
            State::Lost(point, line) => {
                let mut whole = vec![*point];
                whole.extend(line);
                whole
            }
            State::Ko(point) => vec![*point],
            State::Shown(line) => line.clone(),
        };
        let mut board = self.board.clone();
        let mut stone = Stone::Black;
        let mut labels: Vec<(usize, String)> = Vec::new();
        for (index, &point) in line.iter().enumerate() {
            board.place_as_recorded(point, stone);
            labels.retain(|(at, _)| *at != point);
            labels.push((point, (index + 1).to_string()));
            stone = stone.other();
        }
        // A numbered stone captured further on has nowhere to carry its
        // number, and a number on an empty point would read as a move.
        labels.retain(|(at, _)| board.at(*at).is_some());
        let last = line.last().copied();
        if labels.len() < 2 {
            labels.clear();
        }
        Shown {
            board,
            last,
            labels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY: &str = "t1 live\n0 0 6 5\nblack bacaabbb\nwhite dadbbcccac\n\
                        +aa -..cb ~db\n";

    #[test]
    fn every_problem_in_the_file_can_be_read() {
        let ours = parse(FILE).expect("every block is a problem").len();
        let tactics = parse(TACTICS).expect("every block is a problem").len();
        let problems = all();
        assert_eq!(problems.len(), ours + tactics);
        assert!(ours >= 90 && tactics >= 250, "only {ours} and {tactics}");
        let mut ids: Vec<_> = problems.iter().map(|problem| problem.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), problems.len(), "an id is used twice");
        for set in Set::ALL.into_iter().filter(|set| !set.is_book()) {
            assert!(problems.iter().any(|problem| problem.set() == set));
        }
    }

    #[test]
    fn every_stone_of_every_line_is_legal_and_drawn() {
        for problem in all() {
            let shown = |point: usize| {
                let window = problem.window;
                let (column, row) = (point % MAX_LINES, point / MAX_LINES);
                (window.left..window.left + window.columns).contains(&column)
                    && (window.top..window.top + window.rows).contains(&row)
            };
            for point in 0..problem.board.size() {
                if problem.board.at(point).is_some() {
                    assert!(shown(point), "{}: a stone is off the picture", problem.id);
                    assert!(problem.board.chain(point).1 > 0, "{}", problem.id);
                }
            }
            // Walks to every position the file can reach.
            let mut open = vec![(0, problem.board.clone())];
            let mut met = vec![false; problem.nodes.len()];
            while let Some((node, board)) = open.pop() {
                if std::mem::replace(&mut met[node], true) {
                    continue;
                }
                let mut right = 0;
                for (at, verdict) in &problem.nodes[node] {
                    let mut after = board.clone();
                    if let Some(point) = *at {
                        assert!(shown(point), "{}", problem.id);
                        after.place(point, Stone::Black).expect(problem.id);
                    }
                    match verdict {
                        Verdict::Right(reply) => {
                            right += 1;
                            assert!(at.is_some(), "{}: passing wins", problem.id);
                            if let Some((white, next)) = *reply {
                                after.place(white, Stone::White).expect(problem.id);
                                assert!(shown(white), "{}", problem.id);
                                open.push((next, after));
                            }
                        }
                        Verdict::Wrong(line) => {
                            let mut stone = Stone::White;
                            for &point in line {
                                assert!(shown(point), "{}", problem.id);
                                after.place(point, stone).expect(problem.id);
                                stone = stone.other();
                            }
                        }
                        Verdict::Ko => {}
                    }
                }
                assert!(right > 0, "{}: a position with no answer", problem.id);
            }
            assert!(met.into_iter().all(|met| met), "{}", problem.id);
        }
    }

    /// The scripts that made the file have their own idea of the rules. This
    /// plays the answers out by the app's.
    #[test]
    fn the_marked_stones_are_taken_or_get_away_as_the_answer_says() {
        for problem in parse(TACTICS).expect("problems") {
            let marked = problem.targets[0];
            let mut open = vec![(0, problem.board.clone())];
            while let Some((node, board)) = open.pop() {
                for (at, verdict) in &problem.nodes[node] {
                    let (Some(point), Verdict::Right(reply)) = (at, verdict) else {
                        continue;
                    };
                    let mut after = board.clone();
                    after.place(*point, Stone::Black).expect(problem.id);
                    if let Some((white, next)) = *reply {
                        after.place(white, Stone::White).expect(problem.id);
                        assert!(after.at(marked).is_some(), "{}", problem.id);
                        open.push((next, after));
                        continue;
                    }
                    let (_, liberties) = after.chain(marked);
                    match problem.goal {
                        // Taken, or with a single liberty and nothing White
                        // can do about it, which the search has proved.
                        Goal::Catch => assert!(liberties < 3, "{}", problem.id),
                        _ => assert!(liberties > 1, "{}", problem.id),
                    }
                }
            }
        }
    }

    #[test]
    fn every_problem_from_a_game_is_a_position_of_that_game() {
        for problem in parse(TACTICS).expect("problems") {
            let (file, number) = problem.from.expect(problem.id);
            let text = crate::masters::text(file).expect(file);
            let record = crate::sgf::read(text.as_bytes()).expect(file).remove(0);
            let seen = record.seen(record.at_move(0, number));
            // The colours are changed round when it was White to play.
            let same = |changed: bool| {
                (0..seen.board.size())
                    .filter(|&point| problem.window.holds(point))
                    .all(|point| {
                        let there = seen.board.at(point);
                        let there = if changed {
                            there.map(Stone::other)
                        } else {
                            there
                        };
                        there == problem.board.at(point)
                    })
            };
            assert!(same(false) || same(true), "{}", problem.id);
        }
    }

    #[test]
    fn following_the_answer_solves_every_problem() {
        for (index, problem) in all().iter().enumerate() {
            let mut attempt = Attempt::new(index, problem);
            for _ in 0..problem.nodes.len() {
                let right = problem.nodes[attempt.node]
                    .iter()
                    .find(|(_, verdict)| matches!(verdict, Verdict::Right(_)))
                    .and_then(|(at, _)| *at)
                    .expect("a right move");
                assert!(attempt.play(problem, right));
                if attempt.solved() {
                    break;
                }
            }
            assert!(attempt.solved(), "{}", problem.id);
            let trail = attempt.trail().to_vec();
            assert_eq!(Attempt::resume(index, problem, &trail), attempt);
        }
    }

    #[test]
    fn a_wrong_move_shows_why_and_undo_takes_it_back() {
        let problem = parse(TINY).expect("tiny").remove(0);
        let mut attempt = Attempt::new(0, &problem);
        assert_eq!(attempt.status(&problem), "Black to play and live");
        // Far from the fight, so White gets the first move in it.
        assert!(attempt.play(&problem, 200));
        assert_eq!(attempt.status(&problem), "Black dies, as numbered");
        assert_eq!(attempt.shown().labels.len(), 2);
        assert!(
            !attempt.play(&problem, 0),
            "the move has to come back first"
        );
        assert!(attempt.undo(&problem));
        assert!(attempt.playing());
        assert!(attempt.play(&problem, 0));
        assert!(attempt.solved());
        assert!(attempt.undo(&problem));
        assert!(!attempt.undo(&problem));
    }

    #[test]
    fn a_ko_is_named_and_does_not_count_as_solved() {
        let problem = parse(TINY).expect("tiny").remove(0);
        let mut attempt = Attempt::new(0, &problem);
        // The point is taken in the drawing, so it is refused as a stone.
        assert!(!attempt.play(&problem, 22));
        attempt.state = State::Ko(200);
        assert!(!attempt.solved());
        assert!(attempt.status(&problem).contains("ko"));
        assert!(attempt.undo(&problem));
    }

    #[test]
    fn the_answer_can_be_shown_and_put_away() {
        let problem = parse(TINY).expect("tiny").remove(0);
        let mut attempt = Attempt::new(0, &problem);
        attempt.show(&problem);
        assert!(!attempt.solved());
        assert_eq!(attempt.shown().last, Some(0));
        assert!(attempt.undo(&problem));
        assert!(attempt.playing());
    }

    #[test]
    fn a_saved_attempt_that_no_longer_fits_goes_back_as_far_as_it_does() {
        let problem = parse(TINY).expect("tiny").remove(0);
        let attempt = Attempt::resume(0, &problem, &[200, 0]);
        assert_eq!(attempt, Attempt::new(0, &problem));
    }

    #[test]
    fn a_damaged_problem_is_refused_and_not_half_read() {
        for block in [
            "",
            "t1",
            "t1 live",
            "t1 live\n0 0 5\nblack aa\nwhite bb\n+cc",
            "t1 live\n0 0 5 5\nblack a\nwhite bb\n+cc",
            "t1 live\n0 0 5 5\nblack aa\nwhite bb",
            "t1 live\n0 0 5 5\nblack aa\nwhite bb\n+ccdd9",
            "t1 live\n0 0 5 5\nblack aa\nwhite bb\n!cc",
        ] {
            assert_eq!(problem(block), None, "{block}");
        }
    }
}
