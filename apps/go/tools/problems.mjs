// Chooses the problems that ship, and writes assets/problems.txt.
//
//   node problems.mjs write SHAPES.jsonl...
//   node problems.mjs check [ID...]
//
// `check` reads the finished file back, and proves every verdict in it again
// from nothing but the drawings.

import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { BLACK, chainAt, EMPTY, NEIGHBOURS, regionsAround, SIDE, Views, WHITE } from './solve.mjs';
import { name, point, written } from './tree.mjs';
import { canonical } from './shapes.mjs';

const FILE = fileURLToPath(new URL('../assets/problems.txt', import.meta.url));

// How many shapes of each depth: the number of moves Black has to find.
const WANTED = { 1: 12, 2: 28, 3: 32, 4: 28 };

const HEADER = `# Life-and-death problems for the app. Made by tools/problems.mjs; do not edit.
#
# A problem is a line with its id and what Black must do; the part of a 19-line
# board to show, as left, top, columns and rows; the black and the white stones;
# and one line for each position in which Black is to play. There, "+" is a move
# that wins, followed by White's best answer and the line to go on from; "-" is
# a move that loses, followed by the moves that show it; "~" only makes a ko.
# The move ".." stands for every move not listed.
`;

const read = (path) =>
  fs.readFileSync(path, 'utf8').trim().split('\n').filter(Boolean).map((line) => JSON.parse(line));

const cells = (problem) => [...problem.board].map(Number);

// A position with its colours put back to defender and attacker, so that the
// same shape to save and to kill counts as one.
const bare = (problem) => {
  const swap = problem.goal === 'live' ? (stone) => stone : (stone) => (stone ? 3 - stone : 0);
  return canonical(cells(problem).map(swap));
};

// The outline of the empty space, for not showing the same room too often
// in one set.
const room = (problem) => {
  const defender = problem.goal === 'live' ? BLACK : WHITE;
  const board = cells(problem);
  const inside = board.map((stone) => (stone === defender ? 1 : 0));
  return canonical(inside);
};

// Whether every verdict stands up to being proved a second time. A ko that
// goes round for ever can come out either way, and has no place here.
const holds = (problem) =>
  notProved(
    cells(problem),
    problem.goal,
    written(problem.nodes).map((node) => node.split(' ')),
  )?.length === 0;

function chooseShapes(all) {
  const met = new Set();
  const rooms = new Map();
  const chosen = [];
  const groups = { 1: [], 2: [], 3: [], 4: [] };
  for (const problem of all) {
    const right = problem.nodes[0].find((move) => move.kind === 'right');
    // With only two or three points to try there is nothing to work out.
    if (problem.tried < 5 || !right) continue;
    // A first move that takes most of the stones in question is no puzzle.
    const board = cells(problem);
    const beside = NEIGHBOURS[right.at].filter((at) => board[at] === WHITE);
    if (problem.goal === 'kill' && problem.depth === 1 && beside.length > 2) continue;
    groups[Math.min(4, problem.depth)].push(problem);
  }
  for (const [depth, group] of Object.entries(groups)) {
    // Spread over easy and hard alike, and taking turns between saving and
    // killing, so that the set does not lean one way.
    group.sort((one, other) => one.work - other.work);
    const goals = { live: 0, kill: 0 };
    const step = Math.max(1, Math.floor(group.length / (WANTED[depth] * 6)));
    for (let start = 0; start < step && goals.live + goals.kill < WANTED[depth]; start += 1) {
      for (let at = start; at < group.length; at += step) {
        const problem = group[at];
        const taken = goals.live + goals.kill;
        if (taken >= WANTED[depth]) break;
        if (goals[problem.goal] * 2 > taken) continue;
        // Wait for its share of the way through the group.
        if (at / group.length < (taken - 1) / WANTED[depth] && start === 0) continue;
        const shape = bare(problem);
        const space = room(problem);
        if (met.has(shape) || (rooms.get(space) ?? 0) >= 2) continue;
        if (!holds(problem)) continue;
        met.add(shape);
        rooms.set(space, (rooms.get(space) ?? 0) + 1);
        goals[problem.goal] += 1;
        chosen.push(problem);
      }
    }
  }
  const hard = (problem) => [problem.depth, problem.work];
  return chosen.sort((one, other) => {
    const [a, b] = [hard(one), hard(other)];
    return a[0] - b[0] || a[1] - b[1];
  });
}

function view(problem) {
  const used = new Set(cells(problem).flatMap((stone, at) => (stone === EMPTY ? [] : [at])));
  for (const move of problem.nodes.flat()) {
    for (const at of [move.at, move.reply ?? -1, ...(move.line ?? [])]) if (at >= 0) used.add(at);
  }
  const across = [...used].map((at) => at % SIDE);
  const down = [...used].map((at) => Math.floor(at / SIDE));
  const span = (from, to, least) => {
    // A stone near the edge shows the edge, since that is what matters most
    // about where it stands.
    let first = from <= 3 ? 0 : from - 1;
    const last = Math.min(SIDE - 1, Math.max(to + 1, first + least - 1));
    first = Math.max(0, Math.min(first, last - least + 1));
    return [first, last - first + 1];
  };
  const [left, columns] = span(Math.min(...across), Math.max(...across), 8);
  const [top, rows] = span(Math.min(...down), Math.max(...down), 6);
  return `${left} ${top} ${columns} ${rows}`;
}

function entry(id, problem) {
  const stones = (colour) =>
    cells(problem).flatMap((stone, at) => (stone === colour ? [name(at)] : [])).join('');
  return [
    `${id} ${problem.goal}`,
    view(problem),
    `black ${stones(BLACK)}`,
    `white ${stones(WHITE)}`,
    ...written(problem.nodes),
  ].join('\n');
}

export function parse(text) {
  return text
    .split('\n\n')
    .map((block) => block.trim())
    .filter((block) => block && !block.startsWith('#'))
    .map((block) => {
      const [head, window, black, white, ...nodes] = block.split('\n');
      const [id, goal] = head.split(' ');
      const board = new Int8Array(SIDE * SIDE);
      const pairs = (line) => line.slice(6).match(/../g) ?? [];
      for (const at of pairs(black)) board[point(at)] = BLACK;
      for (const at of pairs(white)) board[point(at)] = WHITE;
      return { id, goal, window, board, nodes: nodes.map((node) => node.split(' ')) };
    });
}

// Plays a move on a whole board, the way the app does, and returns the board
// after it, or null when the rules refuse it.
function played(board, at, stone) {
  if (board[at] !== EMPTY) return null;
  const next = Int8Array.from(board);
  next[at] = stone;
  for (const near of NEIGHBOURS[at]) {
    if (next[near] !== 3 - stone) continue;
    const { stones, liberties } = chainAt(next, near);
    if (liberties.size === 0) for (const taken of stones) next[taken] = EMPTY;
  }
  return chainAt(next, at).liberties.size === 0 ? null : next;
}

// Proves every verdict of a problem again from nothing but its drawing, going
// through its positions as a reader would, and returns the ones that were not,
// or null when no region covers its first moves.
function notProved(board, goal, nodes) {
  const defends = goal === 'live';
  const defender = defends ? BLACK : WHITE;
  const [mine, theirs] = defends ? ['life', 'death'] : ['death', 'life'];
  const where = (text) => (text.slice(1, 3) === '..' ? null : point(text.slice(1, 3)));
  const listed = nodes[0].map(where).filter((at) => at !== null);
  const group = new Set([...board.keys()].filter((at) => board[at] === defender));
  const regions = regionsAround(board, group, defender);
  if (regions.length === 0 || !listed.every((at) => regions.at(-1).has(at))) return null;
  const views = new Views(board, regions, defender, 1_000_000);
  const fight = views.main;
  const claims = {
    '+': (state) => views.proves(mine, state, !defends, { tries: 4 }),
    '-': (state) => views.proves(theirs, state, !defends, { tries: 4 }),
    '~': (state) => views.proves(mine, state, !defends, { helped: true, tries: 4 }),
  };
  const failed = [];
  const met = new Set([0]);
  const queue = [{ index: 0, state: { ...fight.start, ko: -1 }, seen: board }];
  // The search keeps its own small board. What the reader sees is the whole
  // one, so the two must hold the same stones after every move.
  const same = (state, whole) =>
    whole !== null &&
    fight.points.every((at, i) => {
      const [mineHere, theirsHere] = [(state.d >> i) & 1, (state.a >> i) & 1];
      return whole[at] === (mineHere ? defender : theirsHere ? 3 - defender : EMPTY);
    });
  for (const { index, state, seen } of queue) {
    for (const text of nodes[index]) {
      const at = where(text);
      const next =
        at === null ? { ...state, ko: -1 } : fight.play(state, fight.index.get(at), defends, true);
      if (!next || !claims[text[0]](next)) {
        failed.push(`${text} on line ${index + 1}`);
        continue;
      }
      const after = at === null ? seen : played(seen, at, BLACK);
      if (!same(next, after)) {
        failed.push(`the board after ${text} on line ${index + 1}`);
        continue;
      }
      if (text[0] === '-') {
        // The moves that show why it fails, White's first.
        let now = next;
        let whole = after;
        const line = text.slice(3).match(/../g) ?? [];
        line.forEach((move, turn) => {
          const ours = turn % 2 === 1;
          now &&= fight.play(now, fight.index.get(point(move)), ours === defends, true);
          whole &&= played(whole, point(move), ours ? BLACK : WHITE);
        });
        if (!now || !same(now, whole)) failed.push(`the moves in ${text} on line ${index + 1}`);
      }
      if (text[0] !== '+' || text.length === 3) continue;
      // White's answer is shown on the board, so it has to be a legal move.
      const then = Number(text.slice(5));
      const answer = fight.play(next, fight.index.get(point(text.slice(3, 5))), !defends, true);
      const reply = played(after, point(text.slice(3, 5)), WHITE);
      if (!answer || !same(answer, reply)) failed.push(`the answer in ${text} on line ${index + 1}`);
      else if (!met.has(then)) {
        met.add(then);
        queue.push({ index: then, state: answer, seen: reply });
      }
    }
  }
  return failed;
}

function check(only) {
  let moves = 0;
  let failed = 0;
  for (const { id, goal, board, nodes } of parse(fs.readFileSync(FILE, 'utf8'))) {
    if (only.length > 0 && !only.includes(id)) continue;
    moves += nodes.flat().length;
    const left = notProved(board, goal, nodes);
    if (left === null) console.log(`${id}: no region covers its moves`);
    for (const text of left ?? []) console.log(`${id}: ${text}, not proved again`);
    failed += left?.length ?? 1;
  }
  console.log(`${moves} verdicts tried, ${failed} not proved again`);
  if (failed > 0) process.exitCode = 1;
}

if (process.argv[1]?.endsWith('problems.mjs')) {
  const [mode, ...paths] = process.argv.slice(2);
  if (mode === 'check') check(paths);
  else if (mode === 'write') {
    const shapes = chooseShapes(paths.flatMap(read));
    const blocks = [HEADER, ...shapes.map((problem, index) => entry(`s${index + 1}`, problem))];
    fs.mkdirSync(fileURLToPath(new URL('../assets', import.meta.url)), { recursive: true });
    fs.writeFileSync(FILE, `${blocks.map((block) => block.trimEnd()).join('\n\n')}\n`);
    console.log(`${shapes.length} problems`);
  }
}
