// Makes eye-shape problems: a closed wall round a few empty points at the
// corner or the side, with stones already inside, where exactly one move
// works. The shapes are drawn at random from a fixed seed and kept only when
// solve.mjs has settled every move in them.
//
//   node shapes.mjs PART PARTS OUT.jsonl SECONDS

import fs from 'node:fs';
import { BLACK, EMPTY, NEIGHBOURS, SIDE, WHITE } from './solve.mjs';
import { depth, Tree } from './tree.mjs';

function chance(seed) {
  let state = seed | 1;
  return (limit) => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) % limit;
  };
}

const around = (at) => {
  const near = [];
  const [x, y] = [at % SIDE, Math.floor(at / SIDE)];
  for (let down = -1; down <= 1; down += 1) {
    for (let across = -1; across <= 1; across += 1) {
      const [column, row] = [x + across, y + down];
      if ((down || across) && column >= 0 && row >= 0 && column < SIDE && row < SIDE) {
        near.push(row * SIDE + column);
      }
    }
  }
  return near;
};

export function shape(pick) {
  const corner = pick(2) === 0;
  const size = 3 + pick(6);
  const room = new Set([corner ? 0 : 8]);
  while (room.size < size) {
    const from = [...room][pick(room.size)];
    const next = NEIGHBOURS[from][pick(NEIGHBOURS[from].length)];
    if (Math.floor(next / SIDE) < 3 && next % SIDE < 14) room.add(next);
  }
  const defender = pick(2) === 0 ? BLACK : WHITE;
  const attacker = 3 - defender;
  const wall = new Set();
  for (const at of room) for (const near of around(at)) if (!room.has(near)) wall.add(near);
  const board = new Int8Array(SIDE * SIDE);
  for (const at of wall) board[at] = defender;
  for (const at of wall) {
    for (const near of around(at)) {
      if (!room.has(near) && !wall.has(near)) board[near] = attacker;
    }
  }
  // Gaps in the wall, and stones already inside.
  const walls = [...wall];
  for (let gaps = pick(3); gaps > 0; gaps -= 1) board[walls[pick(walls.length)]] = EMPTY;
  const rooms = [...room];
  for (let stones = pick(3); stones > 0; stones -= 1) {
    board[rooms[pick(rooms.length)]] = pick(3) === 0 ? defender : attacker;
  }
  const points = new Set([...room, ...wall]);
  return { board, points, defender, corner };
}

// One text for a position and all its turns and reflections.
export function canonical(board) {
  const forms = [];
  for (let turn = 0; turn < 8; turn += 1) {
    let form = '';
    for (let at = 0; at < SIDE * SIDE; at += 1) form += board[turned(at, turn)];
    forms.push(form);
  }
  return forms.sort()[0];
}

export function turned(at, turn) {
  let [x, y] = [at % SIDE, Math.floor(at / SIDE)];
  if (turn & 1) x = SIDE - 1 - x;
  if (turn & 2) y = SIDE - 1 - y;
  if (turn & 4) [x, y] = [y, x];
  return y * SIDE + x;
}

const breathes = (board) =>
  board.every((stone, start) => {
    if (stone === EMPTY) return true;
    const met = new Set([start]);
    const queue = [start];
    while (queue.length > 0) {
      for (const near of NEIGHBOURS[queue.pop()]) {
        if (board[near] === EMPTY) return true;
        if (board[near] === stone && !met.has(near)) {
          met.add(near);
          queue.push(near);
        }
      }
    }
    return false;
  });

if (process.argv[1]?.endsWith('shapes.mjs')) {
  const [part, , out, seconds] = process.argv.slice(2);
  const pick = chance(977 * (Number(part) + 1));
  const met = new Set();
  const until = Date.now() + Number(seconds) * 1000;
  while (Date.now() < until) {
    const { board, points, defender, corner } = shape(pick);
    if (!breathes(board)) continue;
    if ([...points].filter((at) => board[at] === EMPTY).length < 3) continue;
    if (points.size > 28) continue;
    const key = canonical(board);
    if (met.has(key)) continue;
    met.add(key);
    const tree = new Tree(board, [points], defender, 15_000);
    const nodes = tree.build();
    if (nodes === null) continue;
    const right = nodes[0].filter((move) => move.kind === 'right');
    if (right.length !== 1) continue;
    const problem = {
      board: [...board].join(''),
      goal: defender === BLACK ? 'live' : 'kill',
      corner,
      depth: depth(nodes),
      work: tree.work,
      tried: nodes[0].length - 1,
      nodes,
    };
    fs.appendFileSync(out, `${JSON.stringify(problem)}\n`);
  }
}
